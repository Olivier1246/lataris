import { afterEach, describe, expect, it } from "vitest";
import { createScreenGuard, RESTORE_RETRIES_MS, type ScreenBridge, type ScreenClock, screenBridge } from "./screen";

/** An app bridge whose calls (and its answer to the page load's first call, `ready`) are answered by hand. */
function fakeApp(readyAtOnce = true) {
  const calls: boolean[] = [];
  const pending: { resolve: () => void; reject: () => void }[] = [];
  let boot: { resolve: () => void; reject: () => void } | null = null;
  const ready = readyAtOnce
    ? Promise.resolve()
    : new Promise<void>((resolve, reject) => {
        boot = { resolve, reject: () => reject(new Error("no")) };
      });
  const bridge: ScreenBridge = {
    ready,
    secure: (on) => {
      calls.push(on);
      return new Promise<void>((resolve, reject) => pending.push({ resolve, reject: () => reject(new Error("no")) }));
    },
  };
  /** Answer the oldest call. */
  const answer = async (ok = true) => {
    const p = pending.shift();
    if (!p) throw new Error("no call to answer");
    if (ok) p.resolve();
    else p.reject();
    await settle();
  };
  /** Answer the first call of the page load. */
  const booted = async (ok = true) => {
    if (ok) boot?.resolve();
    else boot?.reject();
    await settle();
  };
  return { bridge, calls, pending, answer, booted };
}

/** Frames and timers run by hand. */
function fakeClock() {
  let frames: { f: () => void }[] = [];
  let timers: { ms: number; f: () => void }[] = [];
  const clock: ScreenClock = {
    frames(f) {
      const w = { f };
      frames.push(w);
      return () => {
        frames = frames.filter((x) => x !== w);
      };
    },
    after(ms, f) {
      const w = { ms, f };
      timers.push(w);
      return () => {
        timers = timers.filter((x) => x !== w);
      };
    },
  };
  /** The page draws its frames. */
  const frame = async () => {
    const now = frames;
    frames = [];
    for (const w of now) w.f();
    await settle();
  };
  /** The waiting timers fire; their waits. */
  const tick = async () => {
    const now = timers;
    timers = [];
    for (const w of now) w.f();
    await settle();
    return now.map((w) => w.ms);
  };
  return { clock, frame, tick, waiting: () => frames.length };
}

/** Let promise callbacks and queued microtasks run. */
const settle = async () => {
  for (let i = 0; i < 10; i++) await Promise.resolve();
};

/** A guard over a fake app and clock, its shell up and the protection lifted. */
async function lifted() {
  const app = fakeApp();
  const time = fakeClock();
  const g = createScreenGuard(() => app.bridge, time.clock);
  g.attach();
  await settle();
  await time.frame();
  await app.answer();
  return { app, time, g };
}

describe("the screen protection (FLAG_SECURE in the app)", () => {
  it("starts protected and says nothing before the shell is up", async () => {
    const app = fakeApp();
    const g = createScreenGuard(() => app.bridge, fakeClock().clock);
    await settle();
    expect(app.calls).toEqual([]);
    expect(g.lifted()).toBe(false);
    expect(g.safe()).toBe(true);
  });

  it("counts the page load's protection as confirmed only once the app has answered it", async () => {
    const app = fakeApp(false);
    const time = fakeClock();
    const g = createScreenGuard(() => app.bridge, time.clock);
    g.hold();
    await settle();
    expect(g.safe()).toBe(false);
    await app.booted();
    expect(g.safe()).toBe(true);
    expect(app.calls).toEqual([]);
  });

  it("asks for the protection itself when the page load's call failed", async () => {
    const app = fakeApp(false);
    const g = createScreenGuard(() => app.bridge, fakeClock().clock);
    g.hold();
    await app.booted(false);
    expect(g.safe()).toBe(false);
    expect(app.calls).toEqual([true]);
    await app.answer();
    expect(g.safe()).toBe(true);
  });

  it("is lifted only by the shell's explicit report, after two frames, once the app confirms it", async () => {
    const app = fakeApp();
    const time = fakeClock();
    const g = createScreenGuard(() => app.bridge, time.clock);
    g.attach();
    await settle();
    expect(app.calls).toEqual([]);
    expect(time.waiting()).toBe(1);
    await time.frame();
    expect(app.calls).toEqual([false]);
    expect(g.lifted()).toBe(false);
    expect(g.safe()).toBe(false);
    await app.answer();
    expect(g.lifted()).toBe(true);
  });

  it("is on while any secret view is mounted, and off again two frames after the last one unmounts", async () => {
    const { app, time, g } = await lifted();
    const words = g.hold();
    expect(app.calls).toEqual([false, true]);
    // The secret is not drawn until the app confirms.
    expect(g.safe()).toBe(false);
    await app.answer();
    expect(g.safe()).toBe(true);
    const check = g.hold();
    words();
    await settle();
    await time.frame();
    expect(app.calls).toEqual([false, true]);
    check();
    await settle();
    // The last frame may still show the secret: nothing is lifted before two more are drawn.
    expect(app.calls).toEqual([false, true]);
    await time.frame();
    expect(app.calls).toEqual([false, true, false]);
    await app.answer();
    expect(g.lifted()).toBe(true);
  });

  it("a secret view mounting while a lift waits for its frames cancels the lift", async () => {
    const { app, time, g } = await lifted();
    const first = g.hold();
    await app.answer();
    first();
    await settle();
    expect(time.waiting()).toBe(1);
    const second = g.hold();
    expect(time.waiting()).toBe(0);
    await time.frame();
    expect(app.calls).toEqual([false, true]);
    expect(g.safe()).toBe(true);
    second();
  });

  it("lifts nothing when one secret view replaces another in the same update", async () => {
    const { app, time, g } = await lifted();
    const first = g.hold();
    await app.answer();
    first();
    const second = g.hold();
    await settle();
    await time.frame();
    expect(app.calls).toEqual([false, true]);
    expect(g.safe()).toBe(true);
    second();
  });

  it("a secret that mounts while a lift is on its way waits for the protection to come back", async () => {
    const app = fakeApp();
    const time = fakeClock();
    const g = createScreenGuard(() => app.bridge, time.clock);
    g.attach();
    await settle();
    await time.frame();
    g.hold();
    expect(g.safe()).toBe(false);
    await app.answer();
    // The lift landed; the restore follows at once.
    expect(app.calls).toEqual([false, true]);
    expect(g.safe()).toBe(false);
    await app.answer();
    expect(g.safe()).toBe(true);
  });

  it("a restore that fails is tried again, the secret hidden meanwhile, and then succeeds", async () => {
    const { app, time, g } = await lifted();
    g.hold();
    await app.answer(false);
    expect(g.safe()).toBe(false);
    expect(await time.tick()).toEqual([RESTORE_RETRIES_MS[0]]);
    expect(app.calls).toEqual([false, true, true]);
    expect(g.safe()).toBe(false);
    await app.answer();
    expect(g.safe()).toBe(true);
    expect(g.lifted()).toBe(false);
  });

  it("a restore that fails every try draws the secret anyway (shown rather than lost)", async () => {
    const { app, time, g } = await lifted();
    g.hold();
    await app.answer(false);
    for (const ms of RESTORE_RETRIES_MS) {
      expect(g.safe()).toBe(false);
      expect(await time.tick()).toEqual([ms]);
      await app.answer(false);
    }
    expect(app.calls).toEqual([false, true, true, true, true]);
    expect(g.safe()).toBe(true);
    // No more tries until the wish changes.
    expect(await time.tick()).toEqual([]);
    expect(app.calls).toHaveLength(5);
  });

  it("a failing bridge leaves it on, and is not called again and again", async () => {
    const app = fakeApp();
    const time = fakeClock();
    const g = createScreenGuard(() => app.bridge, time.clock);
    g.attach();
    await settle();
    await time.frame();
    await app.answer(false);
    expect(g.lifted()).toBe(false);
    expect(g.safe()).toBe(true);
    await time.frame();
    await time.tick();
    expect(app.calls).toEqual([false]);
  });

  it("a bridge that throws leaves it on", async () => {
    const calls: boolean[] = [];
    const time = fakeClock();
    const g = createScreenGuard(
      () => ({
        ready: Promise.resolve(),
        secure: (on) => {
          calls.push(on);
          throw new Error("gone");
        },
      }),
      time.clock,
    );
    g.attach();
    await settle();
    await time.frame();
    expect(calls).toEqual([false]);
    expect(g.lifted()).toBe(false);
  });

  it("a second shell leaving restores nothing while the first is up", async () => {
    const { app, g } = await lifted();
    const detach = g.attach();
    await settle();
    detach();
    expect(app.calls).toEqual([false]);
  });

  it("is restored at once when the last shell goes (the page failed)", async () => {
    const app = fakeApp();
    const time = fakeClock();
    const g = createScreenGuard(() => app.bridge, time.clock);
    const detach = g.attach();
    await settle();
    await time.frame();
    await app.answer();
    detach();
    expect(app.calls).toEqual([false, true]);
    await app.answer();
    expect(g.lifted()).toBe(false);
  });

  it("does nothing outside the app", async () => {
    const time = fakeClock();
    const g = createScreenGuard(() => null, time.clock);
    g.attach();
    const release = g.hold();
    await settle();
    expect(time.waiting()).toBe(0);
    expect(g.safe()).toBe(true);
    expect(g.lifted()).toBe(false);
    release();
  });
});

describe("where the bridge comes from", () => {
  const holder = globalThis as { __LATARIS_SCREEN__?: unknown };
  afterEach(() => {
    delete holder.__LATARIS_SCREEN__;
  });

  it("is only the Android app's window script", () => {
    expect(screenBridge()).toBeNull();
    const app = { secure: () => Promise.resolve() };
    holder.__LATARIS_SCREEN__ = app;
    expect(screenBridge()).toBe(app);
  });
});

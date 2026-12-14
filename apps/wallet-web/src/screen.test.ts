import { afterEach, describe, expect, it } from "vitest";
import { createScreenGuard, type ScreenBridge, screenBridge } from "./screen";

/** An app bridge whose calls are recorded and answered by hand. */
function fakeApp() {
  const calls: boolean[] = [];
  const pending: { resolve: () => void; reject: () => void }[] = [];
  const bridge: ScreenBridge = {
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
  return { bridge, calls, pending, answer };
}

/** Let promise callbacks and queued microtasks run. */
const settle = async () => {
  for (let i = 0; i < 10; i++) await Promise.resolve();
};

describe("the screen protection (FLAG_SECURE in the app)", () => {
  it("starts protected and says nothing before the shell is up", async () => {
    const app = fakeApp();
    const g = createScreenGuard(() => app.bridge);
    await settle();
    expect(app.calls).toEqual([]);
    expect(g.lifted()).toBe(false);
    expect(g.safe()).toBe(true);
  });

  it("is lifted only by the shell's explicit report, once the app confirms it", async () => {
    const app = fakeApp();
    const g = createScreenGuard(() => app.bridge);
    g.attach();
    await settle();
    expect(app.calls).toEqual([false]);
    expect(g.lifted()).toBe(false);
    expect(g.safe()).toBe(false);
    await app.answer();
    expect(g.lifted()).toBe(true);
  });

  it("is on while any secret view is mounted, and off again when the last one unmounts", async () => {
    const app = fakeApp();
    const g = createScreenGuard(() => app.bridge);
    g.attach();
    await settle();
    await app.answer();
    const words = g.hold();
    expect(app.calls).toEqual([false, true]);
    // The secret is not drawn until the app confirms.
    expect(g.safe()).toBe(false);
    await app.answer();
    expect(g.safe()).toBe(true);
    const check = g.hold();
    words();
    await settle();
    expect(app.calls).toEqual([false, true]);
    check();
    await settle();
    expect(app.calls).toEqual([false, true, false]);
    await app.answer();
    expect(g.lifted()).toBe(true);
  });

  it("lifts nothing when one secret view replaces another in the same update", async () => {
    const app = fakeApp();
    const g = createScreenGuard(() => app.bridge);
    g.attach();
    await settle();
    await app.answer();
    const first = g.hold();
    await app.answer();
    first();
    const second = g.hold();
    await settle();
    expect(app.calls).toEqual([false, true]);
    expect(g.safe()).toBe(true);
    second();
  });

  it("a secret that mounts while a lift is on its way waits for the protection to come back", async () => {
    const app = fakeApp();
    const g = createScreenGuard(() => app.bridge);
    g.attach();
    await settle();
    g.hold();
    expect(g.safe()).toBe(false);
    await app.answer();
    // The lift landed; the restore follows at once.
    expect(app.calls).toEqual([false, true]);
    expect(g.safe()).toBe(false);
    await app.answer();
    expect(g.safe()).toBe(true);
  });

  it("a failing bridge leaves it on, and is not called again and again", async () => {
    const app = fakeApp();
    const g = createScreenGuard(() => app.bridge);
    g.attach();
    await settle();
    await app.answer(false);
    expect(g.lifted()).toBe(false);
    expect(g.safe()).toBe(true);
    await settle();
    expect(app.calls).toEqual([false]);
  });

  it("a bridge that throws leaves it on", async () => {
    const calls: boolean[] = [];
    const g = createScreenGuard(() => ({
      secure: (on) => {
        calls.push(on);
        throw new Error("gone");
      },
    }));
    g.attach();
    await settle();
    expect(calls).toEqual([false]);
    expect(g.lifted()).toBe(false);
  });

  it("is restored when the shell goes (the page failed)", async () => {
    const app = fakeApp();
    const g = createScreenGuard(() => app.bridge);
    const detach = g.attach();
    await settle();
    await app.answer();
    detach();
    expect(app.calls).toEqual([false, true]);
    await app.answer();
    expect(g.lifted()).toBe(false);
  });

  it("does nothing outside the app", async () => {
    const g = createScreenGuard(() => null);
    g.attach();
    const release = g.hold();
    await settle();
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

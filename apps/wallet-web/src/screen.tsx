// Screenshots in the Android app (docs/ANDROID.md, "Security"): the app's window blocks screenshots, screen
// recordings and the recent-apps picture (FLAG_SECURE) from its start, and this page lifts that only while no
// screen that shows or takes secret material is mounted. The app's window script (apps/mobile/src-tauri/src/shim.js)
// defines `__LATARIS_SCREEN__`; anywhere else (a browser, the desktop app, the browser wallet) it is absent and
// nothing here calls anything.
//
// The rules:
// - Protected until the page says otherwise: nothing is lifted before the shell is up (`ScreenReporter` mounted), and
//   every page load starts protected again (the app does that itself, and the guard counts the protection as
//   confirmed only once the app has answered that first call: the bridge's `ready`).
// - A secret view (`SecretScreen`, `useSecretScreen`) restores the protection the moment it mounts, and draws its
//   secret only once the app has confirmed it (at once when nothing was lifted). A restore that fails is tried again
//   a few times, the secret kept hidden meanwhile; only when every try failed is it drawn anyway (rather than lost).
// - The protection is lifted in one place, `pump` below, once the last secret view has unmounted, the WebView has
//   drawn two frames without it, and while the shell is up. A secret view mounting meanwhile cancels the lift. A lift
//   that fails leaves it on; the shell unmounting (the page failing) restores it.

import { type ReactNode, useEffect, useLayoutEffect, useSyncExternalStore } from "react";

/**
 * The app's call: keep the protection (`true`) or lift it (`false`). `ready` settles with the app's answer to the
 * protection it turns on at every page load (resolved: on).
 */
export type ScreenBridge = { secure: (on: boolean) => Promise<unknown>; ready?: Promise<unknown> };

/** The app's bridge, or null anywhere but the Android app. */
export function screenBridge(): ScreenBridge | null {
  return (globalThis as { __LATARIS_SCREEN__?: ScreenBridge }).__LATARIS_SCREEN__ ?? null;
}

export type ScreenGuard = {
  /** A secret view is mounted until the returned function is called. */
  hold: () => () => void;
  /** The page's shell is up (it may say no secret is on screen) until the returned function is called. */
  attach: () => () => void;
  /** A secret may be drawn: the protection is on as far as the app has confirmed, or there is no app. */
  safe: () => boolean;
  /** The app has confirmed that the protection is lifted. */
  lifted: () => boolean;
  subscribe: (f: () => void) => () => void;
};

/** How the guard waits; each returns a function that cancels the wait. */
export type ScreenClock = {
  /** Until the page has drawn two frames (never while it is hidden and draws none). */
  frames: (f: () => void) => () => void;
  /** `ms` milliseconds. */
  after: (ms: number, f: () => void) => () => void;
};

/** Where `requestAnimationFrame` does not exist, a lift waits this long instead of two frames. */
const NO_FRAMES_MS = 100;

/** The browser's clock. */
export const pageClock: ScreenClock = {
  frames(f) {
    const raf = globalThis.requestAnimationFrame;
    if (typeof raf !== "function") return pageClock.after(NO_FRAMES_MS, f);
    let id = raf(() => {
      id = raf(f);
    });
    return () => globalThis.cancelAnimationFrame(id);
  },
  after(ms, f) {
    const id = setTimeout(f, ms);
    return () => clearTimeout(id);
  },
};

/** The waits before each new try of a restore that failed: then the secret is drawn anyway. */
export const RESTORE_RETRIES_MS = [100, 300, 900];

export function createScreenGuard(bridge: () => ScreenBridge | null = screenBridge, clock: ScreenClock = pageClock): ScreenGuard {
  let held = 0;
  let attached = 0;
  // What the app last confirmed. It starts protected, but counts as confirmed only once the app answered its first
  // call of this page load (`booted`).
  let confirmed = true;
  let booted: "no" | "waiting" | "yes" = "no";
  // The app's state is not known (its first call failed or said nothing) until one of our calls is answered.
  let unknown = false;
  // The call in flight, if any: one at a time, so the last one made is the one in force.
  let inFlight: boolean | null = null;
  // A call that failed (a restore: after its retries) is not repeated until the wish changes (no loop of failing calls).
  let failed: boolean | null = null;
  // A restore that failed, waiting to be tried again: tries made so far, and the wait's cancel.
  let restoreTries = 0;
  let retry: (() => void) | null = null;
  // A lift waiting for two frames (its cancel), and whether those frames have passed.
  let frames: (() => void) | null = null;
  let framed = false;
  let queued = false;
  const listeners = new Set<() => void>();
  const notify = () => {
    for (const f of listeners) f();
  };
  const wanted = () => held > 0 || attached === 0;

  const cancelLift = () => {
    frames?.();
    frames = null;
    framed = false;
  };
  const cancelRetry = () => {
    retry?.();
    retry = null;
    restoreTries = 0;
  };

  /** The bridge once the app has answered the page load's first call; null until then (or without the app). */
  const ready = (): ScreenBridge | null => {
    const b = bridge();
    if (!b) return null;
    if (booted === "no") {
      if (!b.ready) {
        // No word from the app on its first call: unknown, so on only once a call of ours is answered.
        confirmed = false;
        unknown = true;
        booted = "yes";
      } else {
        booted = "waiting";
        b.ready.then(
          () => {
            booted = "yes";
          },
          () => {
            confirmed = false;
            unknown = true;
            booted = "yes";
          },
        ).finally(() => {
          notify();
          pump();
        });
      }
    }
    return booted === "yes" ? b : null;
  };

  const pump = () => {
    const b = ready();
    if (!b || inFlight !== null || retry !== null) return;
    const want = wanted();
    if (want === confirmed || want === failed) return;
    if (!want && !framed) {
      // A lift waits until the WebView has drawn a frame without the secret.
      frames ??= clock.frames(() => {
        frames = null;
        framed = true;
        pump();
      });
      return;
    }
    framed = false;
    // The one place that lifts the protection (want false), and the one that restores it.
    inFlight = want;
    notify();
    let call: Promise<unknown>;
    try {
      call = b.secure(want);
    } catch (e) {
      call = Promise.reject(e);
    }
    call
      .then(
        () => {
          confirmed = want;
          unknown = false;
          failed = null;
          restoreTries = 0;
        },
        () => {
          if (want && restoreTries < RESTORE_RETRIES_MS.length) {
            // A restore that failed is tried again; the secret stays hidden meanwhile.
            const ms = RESTORE_RETRIES_MS[restoreTries] ?? 0;
            restoreTries += 1;
            retry = clock.after(ms, () => {
              retry = null;
              pump();
            });
            return;
          }
          // A lift that failed leaves the protection on. A restore that failed every try cannot be helped from
          // here: the secret is then drawn anyway, rather than lost.
          failed = want;
          restoreTries = 0;
        },
      )
      .finally(() => {
        inFlight = null;
        notify();
        pump();
      });
  };
  // A lift waits for the end of the current task: when one secret view replaces another in the same update, the
  // old one's unmount comes first, and the new one's mount must be counted before anything is lifted.
  const later = () => {
    if (queued) return;
    queued = true;
    queueMicrotask(() => {
      queued = false;
      pump();
    });
  };
  const changed = (restore: boolean) => {
    failed = null;
    if (restore) {
      cancelLift();
      pump();
    } else {
      cancelRetry();
      later();
    }
    notify();
  };

  // The app's answer to its first call is awaited from the start.
  ready();

  return {
    hold() {
      held += 1;
      changed(true);
      let done = false;
      return () => {
        if (done) return;
        done = true;
        held -= 1;
        changed(false);
      };
    },
    attach() {
      attached += 1;
      changed(false);
      let done = false;
      return () => {
        if (done) return;
        done = true;
        attached -= 1;
        changed(true);
      };
    },
    safe: () => {
      if (bridge() === null) return true;
      return ready() !== null && inFlight === null && retry === null && (confirmed || failed === true);
    },
    lifted: () => ready() !== null && inFlight === null && !confirmed && !unknown,
    subscribe(f) {
      listeners.add(f);
      return () => listeners.delete(f);
    },
  };
}

/** The page's one guard. */
export const screenGuard = createScreenGuard();

/** Mark a secret on screen while `active`; true once it may be drawn. */
export function useSecretScreen(active = true): boolean {
  useLayoutEffect(() => (active ? screenGuard.hold() : undefined), [active]);
  return useSyncExternalStore(screenGuard.subscribe, screenGuard.safe, () => true);
}

/** A view that shows or takes secret material: drawn once the screen is protected. */
export function SecretScreen({ children }: { children: ReactNode }) {
  const safe = useSecretScreen();
  return safe ? <>{children}</> : null;
}

/** Mounted once, at the root of the page: from then on the page may say that no secret is on screen. */
export function ScreenReporter() {
  useEffect(() => screenGuard.attach(), []);
  return null;
}

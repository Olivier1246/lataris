// Screenshots in the Android app (docs/ANDROID.md, "Security"): the app's window blocks screenshots, screen
// recordings and the recent-apps picture (FLAG_SECURE) from its start, and this page lifts that only while no
// screen that shows or takes secret material is mounted. The app's window script (apps/mobile/src-tauri/src/shim.js)
// defines `__LATARIS_SCREEN__`; anywhere else (a browser, the desktop app, the browser wallet) it is absent and
// nothing here calls anything.
//
// The rules:
// - Protected until the page says otherwise: nothing is lifted before the shell is up (`ScreenReporter` mounted), and
//   every page load starts protected again (the app does that itself).
// - A secret view (`SecretScreen`, `useSecretScreen`) restores the protection the moment it mounts, and draws its
//   secret only once the app has confirmed it (at once when nothing was lifted).
// - The protection is lifted in one place, `pump` below, once the last secret view has unmounted and while the shell
//   is up. A lift that fails leaves it on; the shell unmounting (the page failing) restores it.

import { type ReactNode, useEffect, useLayoutEffect, useSyncExternalStore } from "react";

/** The app's call: keep the protection (`true`) or lift it (`false`). */
export type ScreenBridge = { secure: (on: boolean) => Promise<unknown> };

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

export function createScreenGuard(bridge: () => ScreenBridge | null = screenBridge): ScreenGuard {
  let held = 0;
  let attached = 0;
  // What the app last confirmed. It starts protected.
  let confirmed = true;
  // The call in flight, if any: one at a time, so the last one made is the one in force.
  let inFlight: boolean | null = null;
  // A call that failed is not repeated until the wish changes (no loop of failing calls).
  let failed: boolean | null = null;
  let queued = false;
  const listeners = new Set<() => void>();
  const notify = () => {
    for (const f of listeners) f();
  };
  const wanted = () => held > 0 || attached === 0;

  const pump = () => {
    const b = bridge();
    if (!b || inFlight !== null) return;
    const want = wanted();
    if (want === confirmed || want === failed) return;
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
          failed = null;
        },
        () => {
          // A lift that failed leaves the protection on; a restore that failed cannot be helped from here.
          failed = want;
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
    if (restore) pump();
    else later();
  };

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
    safe: () => bridge() === null || (inFlight === null && (confirmed || failed === true)),
    lifted: () => bridge() !== null && inFlight === null && !confirmed,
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

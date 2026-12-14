// A new wallet's recovery words are checked before the wallet is used (docs/WALLET.md, "Creating a wallet").
//
// Two pieces:
// - The creation flow (`CreateFlow`): its step and, between `createwallet` and the check, the words. In this page's
//   memory only, never stored; kept here rather than in the page's component so that the shell can hold every route
//   on the flow while it runs, and so the words are dropped in one place once checked.
// - The marker: written before `createwallet` is sent and removed only when the words were checked, in the browser's
//   storage for this origin (localStorage), one per network, naming the wallet it was written for (its creation
//   time, from `getrecoverycard`, once known). While it names the loaded wallet (or a wallet not yet known), the
//   shell shows nothing but the check of the words: a reload, the app closed, or the page left half way cannot leave
//   a wallet in use whose words were never checked. Clearing the site's storage removes it (the wallet health card
//   still says the words were never checked). A restore needs none of this and removes it.

import { useSyncExternalStore } from "react";
import type { RecoveryCard } from "./api";

export type CreateStep = "password" | "words" | "verify" | "done";

export type CreateFlow = {
  step: CreateStep;
  /** The recovery words, from `createwallet` until they are checked. */
  words: string[];
  /** A recovery passphrase was set. */
  passphrase: boolean;
  /** `createwallet` is on its way. */
  creating: boolean;
};

let flow: CreateFlow | null = null;
const listeners = new Set<() => void>();
const notify = () => {
  for (const f of listeners) f();
};
const subscribe = (f: () => void) => {
  listeners.add(f);
  return () => {
    listeners.delete(f);
  };
};

export const getFlow = () => flow;

export function setFlow(next: CreateFlow | null) {
  flow = next;
  notify();
}

/** The creation flow, as React state. */
export function useCreateFlow(): CreateFlow | null {
  return useSyncExternalStore(subscribe, getFlow, getFlow);
}

// ------------------------------------------------------------------------------------------------- the marker

export type Marker = { wallet: string | null };

const PREFIX = "lataris.wallet.words-unchecked.";

/** Where storage cannot be used (blocked): this page's life only. */
const memory = new Map<string, string>();

type Store = Pick<Storage, "getItem" | "setItem" | "removeItem">;

function storage(): Store {
  try {
    const s = globalThis.localStorage;
    if (s) return s;
  } catch {
    // reading `localStorage` itself throws where storage is blocked
  }
  return {
    getItem: (k) => memory.get(k) ?? null,
    setItem: (k, v) => void memory.set(k, v),
    removeItem: (k) => void memory.delete(k),
  };
}

/** The marker of `network`, if one is set. A marker that cannot be read is a marker for an unknown wallet. */
export function readMarker(network: string, store: Store = storage()): Marker | null {
  let raw: string | null;
  try {
    raw = store.getItem(PREFIX + network);
  } catch {
    raw = memory.get(PREFIX + network) ?? null;
  }
  if (raw === null) return null;
  try {
    const v = JSON.parse(raw) as { wallet?: unknown };
    return { wallet: typeof v.wallet === "string" ? v.wallet : null };
  } catch {
    return { wallet: null };
  }
}

export function writeMarker(network: string, marker: Marker, store: Store = storage()) {
  const raw = JSON.stringify(marker);
  memory.set(PREFIX + network, raw);
  try {
    store.setItem(PREFIX + network, raw);
  } catch {
    // kept in memory only
  }
  notify();
}

export function clearMarker(network: string, store: Store = storage()) {
  memory.delete(PREFIX + network);
  try {
    store.removeItem(PREFIX + network);
  } catch {
    // nothing to remove
  }
  notify();
}

/** The marker of `network`, as React state. */
export function useMarker(network: string | null): Marker | null {
  const snapshot = () => (network === null ? null : JSON.stringify(readMarker(network)));
  const raw = useSyncExternalStore(subscribe, snapshot, snapshot);
  return raw === null || raw === "null" ? null : (JSON.parse(raw) as Marker);
}

/** Which wallet a marker names: its creation time (`getrecoverycard`), or null for a wallet that does not say. */
export function walletIdOf(card: Pick<RecoveryCard, "created"> | undefined): string | null {
  return card?.created != null ? `created:${card.created}` : null;
}

// ------------------------------------------------------------------------------------------------- the steps

/** "Create the wallet" pressed: the marker first, so a wallet that may exist from here on is not used unchecked. */
export function startCreating(network: string | null) {
  if (network !== null) writeMarker(network, { wallet: null });
  setFlow({ step: "password", words: [], passphrase: false, creating: true });
}

/** `createwallet` answered with the words. */
export function created(mnemonic: string, passphrase: boolean) {
  setFlow({ step: "words", words: mnemonic.split(" "), passphrase, creating: false });
}

/**
 * `createwallet` failed. The marker stays: an answer that did not arrive may hide a wallet that was made. If none
 * was, it holds nothing (no wallet is loaded), and the next creation or a restore replaces it.
 */
export function creationFailed() {
  setFlow(null);
}

/** Which wallet the marker is for, once `getrecoverycard` says; only a marker still there (not checked meanwhile). */
export function noteWallet(network: string, card: Pick<RecoveryCard, "created">) {
  if (readMarker(network) !== null) writeMarker(network, { wallet: walletIdOf(card) });
}

/** The three words matched: the words leave this page's memory, the marker goes, the wallet may be used. */
export function wordsChecked(network: string | null) {
  if (network !== null) clearMarker(network);
  if (flow !== null) setFlow({ step: "done", words: [], passphrase: false, creating: false });
}

/** A restore from the words: nothing to check. Only reached with no wallet loaded, so a marker there names none. */
export function restoring(network: string | null) {
  if (network !== null) clearMarker(network);
}

// ------------------------------------------------------------------------------------------------- the hold

/** What the shell shows: the creation flow ("flow"), the check of the words ("check"), or the page asked for (null). */
export type Hold = "flow" | "check" | null;

/**
 * The hold on every route. `wallet` is the loaded wallet's id (`walletIdOf`), undefined while it is not known yet.
 * - The flow holds from `createwallet` sent until the words are checked.
 * - Without it (a reload, the app restarted), a marker holds on the check for the loaded wallet it names, or for any
 *   loaded wallet while either id is unknown. A marker for another wallet holds nothing (`staleMarker`).
 */
export function backupHold(a: { flow: CreateFlow | null; marker: Marker | null; loaded: boolean; wallet: string | null | undefined }): Hold {
  const f = a.flow;
  if (f && (f.step === "words" || f.step === "verify" || (f.step === "password" && f.creating))) return "flow";
  if (!a.marker || !a.loaded || staleMarker(a.marker, a.wallet)) return null;
  return "check";
}

/** A marker written for a wallet other than the loaded one. */
export function staleMarker(marker: Marker, wallet: string | null | undefined): boolean {
  return marker.wallet !== null && wallet != null && marker.wallet !== wallet;
}

/** Where the shell sends a held route. */
export const HOLD_PATH = "/create";

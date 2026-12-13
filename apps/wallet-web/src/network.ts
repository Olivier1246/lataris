// Which network the Android app is on, and Settings' switch of it (docs/ANDROID.md, "Networks"). The app's window
// script defines `__LATARIS_NETWORK__`; anywhere else (a browser, the desktop app, the browser wallet) it is absent
// and nothing of this is shown: those builds' networks are fixed or chosen elsewhere. The page asks; the app stops its
// wallet service and light client and starts them on the other network, and the page reloads, for its session is the
// other network's (its badge, its "Get test coins", its wallet).
import { t } from "./i18n/t";

/** The networks the app offers: main (a new install's) and the public test network, whose identifier is devnet. */
export type NetworkId = "main" | "devnet";

/** The network the app is on and the ones it offers (none: it cannot switch). */
export interface NetworkState {
  network: string;
  choices: NetworkId[];
  /** Why the wallet is not running, if it is not. */
  error: string | null;
}

export type SwitchOutcome = "done" | "unchanged" | "unavailable" | "swaps_open" | "failed";

/** A switch's answer: how it ended, the state now, and what failed (the app's own words). */
export interface SwitchAnswer {
  outcome: SwitchOutcome;
  state: NetworkState;
  error: string | null;
}

/** The app's calls (apps/mobile/src-tauri/src/shim.js). */
export interface NetworkBridge {
  status(): Promise<NetworkState>;
  choose(network: NetworkId): Promise<SwitchAnswer>;
}

/** The app's calls, or null outside the Android app. */
export function networkBridge(): NetworkBridge | null {
  return (globalThis as { __LATARIS_NETWORK__?: NetworkBridge }).__LATARIS_NETWORK__ ?? null;
}

/** Whether Settings shows the section: the app offers a choice of networks. */
export function offersSwitch(s: NetworkState | null | undefined): s is NetworkState {
  return s != null && s.choices.length > 1;
}

/** A network's name as people see it: Main, or Testnet for the identifier devnet. */
export function choiceName(id: NetworkId): string {
  return id === "main" ? t("network.main") : t("network.testnet");
}

/** What a network is, in a sentence. */
export function choiceDetail(id: NetworkId): string {
  return id === "main" ? t("network.main_detail") : t("network.testnet_detail");
}

/** What to tell the reader after a switch (null: nothing, it went as asked or nothing changed). */
export function answerText(a: SwitchAnswer): string | null {
  switch (a.outcome) {
    case "done":
    case "unchanged":
      return null;
    case "swaps_open":
      return t("network.swaps_open");
    case "unavailable":
      return t("network.unavailable");
    case "failed":
      return t("network.failed", { detail: a.error ?? "" });
  }
}

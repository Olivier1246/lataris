import { afterEach, describe, expect, it } from "vitest";
import { answerText, choiceDetail, choiceName, type NetworkState, networkBridge, offersSwitch, type SwitchAnswer } from "./network";
import { t } from "./i18n/t";

const holder = globalThis as { __LATARIS_NETWORK__?: unknown };

afterEach(() => {
  delete holder.__LATARIS_NETWORK__;
});

function state(over: Partial<NetworkState> = {}): NetworkState {
  return { network: "main", choices: ["main", "devnet"], error: null, ...over };
}

function answer(over: Partial<SwitchAnswer> = {}): SwitchAnswer {
  return { outcome: "done", state: state(), error: null, ...over };
}

describe("where the network is chosen", () => {
  it("is nowhere but the Android app, whose window script defines it", () => {
    expect(networkBridge()).toBeNull();
    const app = { status: () => Promise.resolve(state()) };
    holder.__LATARIS_NETWORK__ = app;
    expect(networkBridge()).toBe(app);
  });

  it("shows Settings' section only when the app offers a choice", () => {
    expect(offersSwitch(state())).toBe(true);
    expect(offersSwitch(state({ choices: [] }))).toBe(false);
    expect(offersSwitch(state({ choices: ["main"] }))).toBe(false);
    expect(offersSwitch(null)).toBe(false);
    expect(offersSwitch(undefined)).toBe(false);
  });

  it("names the networks as the desktop app does: Main, and Testnet for devnet", () => {
    expect(choiceName("main")).toBe("Main");
    expect(choiceName("devnet")).toBe("Testnet");
    expect(choiceDetail("main")).toBe(t("network.main_detail"));
    expect(choiceDetail("devnet")).toBe(t("network.testnet_detail"));
    expect(t("network.main_detail")).toContain("coins have value");
    expect(t("network.testnet_detail")).toContain("have no value");
  });
});

describe("what a switch says", () => {
  it("says nothing when it went as asked or nothing changed", () => {
    expect(answerText(answer())).toBeNull();
    expect(answerText(answer({ outcome: "unchanged" }))).toBeNull();
  });

  it("says why it was refused or failed", () => {
    expect(answerText(answer({ outcome: "swaps_open" }))).toBe(t("network.swaps_open"));
    expect(answerText(answer({ outcome: "unavailable" }))).toBe(t("network.unavailable"));
    expect(answerText(answer({ outcome: "failed", error: "no room" }))).toBe(t("network.failed", { detail: "no room" }));
  });
});

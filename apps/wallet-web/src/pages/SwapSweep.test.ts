// The sweep screen of a swap's detail view: what is shown or hidden, what the check before sending says, what the
// result says, and how each failure is worded. The screens are rendered to markup (no browser); the flow itself
// (type an address, check, send, the result stays) is in e2e-swap/swap.spec.ts.
import { NBSP } from "@ltr/ui-kit";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import { ApiError, Code } from "../api";
import { en } from "../i18n/en";
import { SweepConfirm, SweepDeposit, SweepFailure, SweepForm, SweepOutcome } from "./SwapSweep";
import { closedText, type DepositLeft, hasDepositLeft, heldText, type SweepResult, type SwapStatus, sweepErrorText, swapsClosed } from "./SwapApi";

const ADDRESS = "tb1qpvc9275lcn5suv6c0k3v0mq3xedcpfw2mkd5j9";
const TXID = "5e2f9a0c3d7b1e8f6a4c2d9b0e7f3a5c1d8b6e4f2a0c9d7b5e3f1a8c6d4b2e0f";

const render = (node: ReactElement) => renderToStaticMarkup(createElement(MemoryRouter, null, node));
/** The characters of a markup with its tags dropped and no gap left (an amount is written in spans, an address in groups). */
const flat = (html: string) => html.replace(/<[^>]*>/g, "").replace(/\s|&nbsp;|\u00a0/g, "");
/** The text of a markup: tags dropped, the entities of React's escaping read back. */
const text = (html: string) =>
  html
    .replace(/<[^>]*>/g, " ")
    .replace(/&#x27;/g, "'")
    .replace(/&amp;/g, "&")
    .replace(/\s+/g, " ");

function left(over: Partial<DepositLeft> = {}): DepositLeft {
  return {
    address: "tb1qqd0tj9r0egjcpkekj8ky0ghatzesu6wy05cgyd",
    total: "0.0005",
    total_units: 50_000,
    sweepable: "0.0005",
    sweepable_units: 50_000,
    held: null,
    ...over,
  };
}

/** The part of a swap the sweep screen reads. */
function swap(over: Partial<SwapStatus> = {}): SwapStatus {
  return { id: "abc", state: "refunded", deposit_left: left(), can_sweep: true, ...over } as SwapStatus;
}

function screen(s: SwapStatus): string {
  const client = new QueryClient();
  client.setQueryData(["swapinfo"], { available: true, network: "testnet", btc_hrp: "tb", pairs: [{ id: "btc", available: true }] });
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(MemoryRouter, null, createElement(SweepDeposit, { s }))));
}

const result = (over: Partial<SweepResult> = {}): SweepResult => ({
  txid: TXID,
  amount: "0.00049",
  amount_units: 49_000,
  fee: "0.00001",
  fee_units: 1_000,
  sent: true,
  again: false,
  not_sent: null,
  ...over,
});

describe("the sweep screen", () => {
  it("is shown when something can be moved, with the amount and the field for the person's own address", () => {
    const html = screen(swap());
    expect(html).toContain(en["swap.sweep_title"]);
    expect(text(html)).toContain(`0.0005 BTC can be moved to a Bitcoin address of your own.`);
    expect(html).toContain(en["swap.your_bitcoin_address"]);
    expect(html).toContain(en["swap.sweep_review"]);
    // Nothing is asked of the wallet before the person has chosen: no check, no result.
    expect(html).not.toContain(en["swap.sweep_check_title"]);
    expect(html).not.toContain(en["swap.sweep_sent"]);
  });

  it("is hidden when nothing can be moved, whatever else the swap shows", () => {
    expect(screen(swap({ can_sweep: false }))).toBe("");
    expect(screen(swap({ can_sweep: undefined }))).toBe("");
    expect(screen(swap({ deposit_left: null }))).toBe("");
    expect(screen(swap({ deposit_left: undefined }))).toBe("");
    // Coins that are all held (not confirmed, kept for the lock) leave the screen out: the swap's own steps show them.
    expect(screen(swap({ can_sweep: false, deposit_left: left({ sweepable: "0", sweepable_units: 0, held: "unconfirmed" }) }))).toBe("");
    expect(screen(swap({ deposit_left: left({ sweepable: "0", sweepable_units: 0 }) }))).toBe("");
  });

  it("says why a part waits", () => {
    const html = screen(swap({ deposit_left: left({ total: "0.0007", total_units: 70_000, held: "unconfirmed" }) }));
    expect(text(html)).toContain(`0.0002 BTC more cannot be moved yet: some of it is not confirmed.`);
    expect(heldText(left())).toBeNull();
    const d = (held: DepositLeft["held"]) => left({ total_units: 70_000, held });
    expect(heldText(d("sweep_pending"))).toBe(`0.0002${NBSP}BTC more cannot be moved yet: a transfer already sent is not confirmed.`);
    expect(heldText(d("needed_to_fund"))).toContain("the swap needs it for its lock");
    expect(heldText(d("swap_output"))).toContain("the swap’s own claim or refund");
    expect(heldText(d(null))).toBeNull();
  });

  it("knows whether coins lie at the deposit address (the sentence of a swap that stopped)", () => {
    expect(hasDepositLeft(swap())).toBe(true);
    expect(hasDepositLeft(swap({ deposit_left: left({ total: "0", total_units: 0, sweepable: "0", sweepable_units: 0 }) }))).toBe(false);
    expect(hasDepositLeft(swap({ deposit_left: null }))).toBe(false);
    expect(hasDepositLeft({})).toBe(false);
    expect(en["swap.this_swap_stopped_with_coins_at_the_deposit"]).toContain("still there and is yours");
    expect(en["swap.this_swap_stopped_with_coins_at_the_deposit"]).not.toContain("Nothing left this wallet");
  });
});

describe("the form", () => {
  const form = (error: string | null) =>
    render(
      createElement(SweepForm, {
        sweepable: 50_000,
        held: null,
        fieldId: "f",
        address: "",
        error,
        onChange: () => {},
        onBlur: () => {},
        onSubmit: () => {},
      }),
    );

  it("shows the address check's error where the field is", () => {
    expect(form(null)).not.toContain('role="alert"');
    const html = form("That is not a Bitcoin address.");
    expect(html).toContain("That is not a Bitcoin address.");
    expect(html).toContain('aria-invalid="true"');
  });
});

describe("the check before anything is sent", () => {
  const html = render(createElement(SweepConfirm, { units: 50_000, to: ADDRESS, pending: false, onSend: () => {}, onBack: () => {} }));

  it("shows the amount, the whole address and the fee", () => {
    const t = text(html);
    expect(t).toContain(en["swap.sweep_check_title"]);
    expect(flat(html)).toContain("0.00050000BTC");
    // The address in full (a Hash with `full` writes every character).
    expect(flat(html)).toContain(ADDRESS);
    expect(t).toContain(en["send.network_fee"]);
  });

  it("says honestly that the fee is not known yet: the estimate, and the cap of a tenth", () => {
    const fee = en["swap.sweep_fee_text"];
    expect(fee).toMatch(/^Not known until it is sent/);
    expect(fee).toContain("estimate");
    expect(fee).toContain("six blocks");
    expect(fee).toContain("10 %");
    expect(fee).toMatch(/nothing is sent/);
    expect(text(html)).toContain(fee);
    expect(text(html)).toContain(en["swap.sweep_final"]);
  });

  it("has the send button and the way back; sending shows that it is under way", () => {
    expect(text(html)).toContain(en["swap.sweep_send"]);
    expect(text(html)).toContain(en["swap.sweep_back"]);
    const busy = render(createElement(SweepConfirm, { units: 50_000, to: ADDRESS, pending: true, onSend: () => {}, onBack: () => {} }));
    expect(text(busy)).toContain(en["send.sending"]);
    expect(busy).toContain("disabled");
  });
});

describe("the result", () => {
  const outcome = (r: SweepResult) => render(createElement(SweepOutcome, { done: { result: r, to: ADDRESS }, pending: false, onSendAgain: () => {} }));

  it("shows what was sent, the fee and the transaction id", () => {
    const html = outcome(result());
    const t = text(html);
    expect(t).toContain(en["swap.sweep_sent"]);
    expect(flat(html)).toContain("0.00049000BTC");
    expect(flat(html)).toContain("0.00001000BTC");
    expect(flat(html)).toContain(ADDRESS);
    expect(flat(html)).toContain(TXID);
    expect(t).toContain(en["swap.sweep_sent_hint"]);
    expect(t).not.toContain(en["swap.sweep_sent_again"]);
    expect(t).not.toContain(en["swap.sweep_send_again"]);
  });

  it("says when a transfer prepared before was sent again", () => {
    expect(text(outcome(result({ again: true })))).toContain(en["swap.sweep_sent_again"]);
  });

  it("says when it is saved but not sent, with the reason, and offers to send it again", () => {
    const t = text(outcome(result({ sent: false, not_sent: "the node refused it: too-long-mempool-chain" })));
    expect(t).toContain("saved but could not be sent now: the node refused it: too-long-mempool-chain.");
    expect(t).toContain(en["swap.sweep_send_again"]);
    expect(t).not.toContain(en["swap.sweep_sent_hint"]);
  });
});

describe("the failures", () => {
  const failure = (e: unknown) => text(render(createElement(SweepFailure, { error: e, from: "/swaps/abc" })));
  const refused = (message: string) => new ApiError(200, message, -4, { reason: "swap_refused" });

  it("send a locked wallet to the unlock, and say so", () => {
    const locked = failure(new ApiError(200, "unlock the wallet to move a swap's deposit", Code.UNLOCK_NEEDED, { reason: "wallet_locked" }));
    expect(locked).toContain(en["swap.unlock_the_wallet_first"]);
    expect(locked).toContain(en["swap.unlock"]);
    const html = render(createElement(SweepFailure, { error: new ApiError(200, "x", Code.UNLOCK_NEEDED), from: "/swaps/abc" }));
    expect(html).toContain('href="/unlock"');
  });

  it("send a wallet unlocked elsewhere to unlock it here", () => {
    const t = failure(new ApiError(200, "unlocked elsewhere", -13, { reason: "unlocked_elsewhere" }));
    expect(t).toContain(en["err.unlocked_elsewhere"]);
    expect(t).toContain(en["swap.unlock"]);
  });

  it("word the refusals of the sweep itself", () => {
    expect(failure(refused("42000 sats less a fee of 100 would be dust: nothing worth moving"))).toContain(en["swap.sweep_error_dust"]);
    expect(failure(refused("the fee would be 6000 sats, more than 5000 (10 % of the 50000 sats moved): choose a lower fee rate or wait"))).toContain(en["swap.sweep_error_fee"]);
    expect(failure(refused("a fee rate of 900 sat/vB is above the most allowed (500 sat/vB)"))).toContain(en["swap.sweep_error_fee"]);
    expect(failure(refused("nothing to move from the deposit address: what is there is not confirmed yet"))).toContain(en["swap.sweep_error_nothing"]);
    expect(failure(refused("that is the swap's deposit address itself"))).toContain(en["swap.sweep_error_own_address"]);
  });

  it("word a wrong network's address and servers that disagree by their reasons", () => {
    const wrong = refused("tb1x is not a Bitcoin address of this network (bc…)");
    expect(sweepErrorText(wrong)).toBeNull();
    expect(failure(new ApiError(200, "tb1x is not a Bitcoin address of this network (bc…)", -8, { reason: "swap_bitcoin_address_invalid" }))).toContain(en["err.swap_bitcoin_address_invalid"]);
    expect(failure(new ApiError(200, "sources disagree", -4, { reason: "swap_sources_disagree" }))).toContain(en["err.swap_sources_disagree"]);
  });

  it("show a refusal nobody worded in the wallet's own sentence with the service's words", () => {
    const t = failure(refused("a new kind of refusal"));
    expect(t).toContain("The swap was refused: a new kind of refusal");
    expect(sweepErrorText(new Error("x"))).toBeNull();
    expect(sweepErrorText(new ApiError(200, "would be dust", -4, { reason: "swap_node_refused" }))).toBeNull();
  });
});

describe("a new swap on the main network", () => {
  const info = (network: string, open: boolean) => ({ network, pairs: [{ id: "btc" as const, asset: "BTC", chain: "bitcoin", available: open, reason: open ? null : ("not_active" as const) }] });

  it("is closed when every pair is, and says so in plain words", () => {
    expect(swapsClosed(info("main", false))).toBe(true);
    expect(swapsClosed(info("testnet", true))).toBe(false);
    expect(swapsClosed({ pairs: [] })).toBe(false);
    expect(closedText(info("main", false))).toBe(en["swap.swaps_are_closed_on_the_main_network"]);
    expect(en["swap.swaps_are_closed_on_the_main_network"]).toBe(
      "Swaps are closed on the main network. They run on Testnet, where coins have no value. A swap started earlier can still be finished or refunded.",
    );
    // Elsewhere the first pair's own reason is given.
    expect(closedText(info("testnet", false))).toBe(en["swap.swaps_are_not_active_on_this_network"]);
  });
});

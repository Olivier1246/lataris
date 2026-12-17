// The two views, rendered to markup as the page draws them (no DOM: react-dom/server). What a reader sees: the state,
// the figures, the notes, the blocks found with their explorer link, the settings with their labels and limits.
import { LocaleProvider } from "@ltr/ui-kit";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { MainView, problemText, SettingsView, stateOf } from "./App";
import type { Snapshot } from "./model";

const HASH = "ab".repeat(32);

function snapshot(over: Partial<Snapshot> = {}): Snapshot {
  return {
    phase: "mining",
    sync: null,
    pause: null,
    error: null,
    wanted: true,
    hashrate_hs: 250,
    network_hashrate_hs: 25_000,
    height: 1_000,
    peers: 3,
    found: [{ height: 990, hash: HASH, state: "in_chain" }],
    launch: { last_free_height: 4_320, first_paid_height: 4_321, blocks_left: 3_321 },
    maturity_blocks: 1_000,
    clock_offset_secs: null,
    settings: { payout_address: "lt1xyz", network: "main", threads: 2, charging_only: true, fast_mode: false, mining_on: true, resume_allowed: true, gave_up: false },
    limits: { max_threads: 4, fast_allowed: false, ram_mb: 6_000 },
    network: "main",
    explorer: "https://explorer.lataris.com",
    notifications: true,
    background_allowed: false,
    ...over,
  };
}

const noop = () => {};
/** The page's figures are grouped with a no-break space; the checks read it as a plain one. */
const plain = (html: string) => html.replace(/[\u00a0\u2009\u202f]/g, " ");
const main = (s: Snapshot, problem: string | null = null, noPeers = false) =>
  plain(
    renderToStaticMarkup(
    <LocaleProvider initial="en">
      <MainView snapshot={s} noPeers={noPeers} busy={false} problem={problem} onStart={noop} onStop={noop} onOpenBlock={noop} />
    </LocaleProvider>,
    ),
  );
const settings = (s: Snapshot, problem: string | null = null) =>
  plain(
    renderToStaticMarkup(
    <LocaleProvider initial="en">
      <SettingsView snapshot={s} problem={problem} saved={false} onSave={noop} onBackground={noop} />
    </LocaleProvider>,
    ),
  );

describe("the main view", () => {
  it("shows the state, the figures, both notes, the launch notice and the block with its explorer link", () => {
    const html = main(snapshot());
    expect(html).toContain("Mining");
    expect(html).toContain("Stop mining");
    expect(html).toContain("250");
    expect(html).toContain("Blocks up to 4 320 pay no reward. Rewards start at block 4 321, in about 2 days.");
    expect(html).toContain("can be spent 1 000 blocks after that block");
    expect(html).toContain("finds a block only rarely");
    expect(html).toContain(`href="https://explorer.lataris.com/block/${HASH}"`);
    expect(html).toContain("Block 990");
  });

  it("names the peers row as the network nodes this phone is connected to, the number once, and the hash rate as this phone's", () => {
    const html = main(snapshot({ peers: 1 }));
    expect(html).toContain("Network nodes connected");
    expect(html).toContain("It is not the number of your devices.");
    expect(html).toContain("This phone&#x27;s hash rate");
    expect(html).not.toMatch(/1 peer/);
  });

  it("never says a reward can be spent after 0 blocks: with no value the line is not shown", () => {
    const html = main(snapshot({ phase: "stopped", wanted: false, maturity_blocks: 0 }));
    expect(html).not.toContain("can be spent");
    expect(html).toContain("finds a block only rarely");
    expect(main(snapshot({ phase: "stopped", wanted: false, maturity_blocks: 100 }))).toContain("can be spent 100 blocks after that block");
  });

  it("says it is looking for other nodes only when told there has been no peer for a while", () => {
    const syncing = snapshot({ phase: "syncing", peers: 0, sync: { height: 0, target: 0 } });
    expect(main(syncing)).not.toContain("Looking for other nodes");
    expect(main(syncing, null, true)).toContain("Looking for other nodes…");
  });

  it("offers Start when stopped, and a link to the settings while there is no payout address", () => {
    const html = main(snapshot({ phase: "stopped", wanted: false, settings: { ...snapshot().settings, payout_address: "", mining_on: false } }));
    expect(html).toContain("Start mining");
    expect(html).toContain('href="#settings"');
    expect(html).toContain("payout address");
  });

  it("says why it waits, and hides the launch notice once rewards have begun", () => {
    const html = main(snapshot({ phase: "paused", pause: "hot", launch: null, found: [] }));
    expect(html).toContain("the phone is warm");
    expect(html).toContain("No block found yet");
    expect(html).not.toContain("pay no reward");
  });

  it("keeps the explorer link out of a build that has no explorer", () => {
    expect(main(snapshot({ explorer: null, network: "regtest" }))).not.toContain("/block/");
  });

  it("says why mining was turned off after repeated crashes, without the notification, until the next Start", () => {
    const off = { ...snapshot().settings, mining_on: false, gave_up: true };
    expect(main(snapshot({ phase: "stopped", wanted: false, settings: off }))).toContain("ended unexpectedly several times in a row");
    expect(main(snapshot({ phase: "stopped", wanted: false, settings: { ...off, gave_up: false } }))).not.toContain("ended unexpectedly");
  });

  it("with notifications off, says that mining does not continue by itself after a restart", () => {
    const html = main(snapshot({ notifications: false }));
    expect(html).toContain("Notifications are off");
    expect(html).toContain("does not continue by itself after the phone restarts");
    expect(html).toContain("it stops when you close the app");
    expect(html).not.toContain("Mining goes on, but");
    expect(main(snapshot())).not.toContain("does not continue by itself");
  });

  it("says when a Stop could not be confirmed", () => {
    expect(problemText("stop_unconfirmed", snapshot().settings)).toContain("could not confirm that mining stopped");
  });

  it("shows a problem of a command as an alert", () => {
    expect(main(snapshot(), "The miner could not start.")).toContain('role="alert"');
  });
});

describe("the state line and the words of a problem", () => {
  it("has a tone for each phase", () => {
    expect(stateOf(snapshot()).tone).toBe("ok");
    expect(stateOf(snapshot({ phase: "error", error: "x" })).tone).toBe("danger");
    expect(stateOf(snapshot({ phase: "syncing", sync: { height: 5, target: 10 } })).text).toContain("5 of 10");
  });

  it("says the phone's clock is wrong, ahead or behind, by about how much", () => {
    const behind = stateOf(snapshot({ phase: "clock_wrong", clock_offset_secs: -9_000 }));
    expect(behind.text).toContain("clock is wrong");
    expect(behind.hint).toContain("behind the network's by about 3 hours");
    expect(behind.hint).toContain("automatic date and time");
    expect(stateOf(snapshot({ phase: "clock_wrong", clock_offset_secs: 9_000 })).hint).toContain("ahead of the network's by about 3 hours");
  });

  it("names the prefix of the network for an address of the other one", () => {
    expect(problemText("address_wrong_network", snapshot().settings)).toContain("lt1");
    expect(problemText("address_wrong_network", { ...snapshot().settings, network: "devnet" })).toContain("tlt1");
    // Saving a draft that switches network names the prefix of the network being saved, not the one saved before.
    expect(problemText("address_wrong_network", { network: "devnet" })).toContain("tlt1");
    expect(problemText("address_wrong_network", { network: "main" })).not.toContain("tlt1");
  });
});

describe("the settings view", () => {
  it("labels every control, offers 1 to the big-core count threads, and explains a disabled fast mode", () => {
    const html = settings(snapshot());
    for (const label of ["Payout address", "Network", "Threads", "Mine only while charging", "Fast mode"]) expect(html).toContain(label);
    expect(html).toContain('<option value="4"');
    expect(html).not.toContain('<option value="5"');
    expect(html).toMatch(/<input[^>]*type="checkbox"[^>]*disabled/);
    expect(html).toContain("less than 8 GB");
  });

  it("says whether background use is allowed, offers Android's question only when it is not, and names the phone makers' own switch", () => {
    const off = settings(snapshot());
    expect(off).toContain("Background use");
    expect(off).toContain("Not allowed");
    expect(off).toContain("Allow background use");
    expect(off).toContain("Mining also works without it");
    expect(off).toContain("Xiaomi, Huawei, Samsung");
    const on = settings(snapshot({ background_allowed: true }));
    expect(on).toContain("Allowed: Android does not limit");
    expect(on).not.toContain("Allow background use");
  });

  it("says that mining goes on until Stop, after the recent apps list, a restart and an update, and that Stop is kept", () => {
    const html = settings(snapshot());
    expect(html).toContain("keeps mining until you press Stop");
    expect(html).toContain("recent apps list");
    expect(html).toContain("after the phone restarts");
    expect(html).toContain("Stop keeps it off, also after a restart");
    expect(html).not.toContain("does not start by itself");
  });

  it("enables fast mode when the phone has the memory", () => {
    const html = settings(snapshot({ limits: { max_threads: 4, fast_allowed: true, ram_mb: 12_000 } }));
    expect(html).not.toMatch(/<input[^>]*type="checkbox"[^>]*disabled/);
  });
});

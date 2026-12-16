import { describe, expect, it } from "vitest";
import { blockHref, expectedBlockSeconds, isOn, launchNotice, lookingForNodes, NO_PEERS_AFTER_MS, span } from "./model";

describe("the expected time to a block", () => {
  it("is a minute divided by the phone's share of the network", () => {
    // 1 H/s of 60 H/s is 1/60 of the network: a block a minute for all of it, so one in an hour for this phone.
    expect(expectedBlockSeconds(1, 60)).toBe(3600);
    expect(expectedBlockSeconds(300, 600)).toBe(120);
  });

  it("is unknown while a rate is unknown or the phone is not hashing", () => {
    expect(expectedBlockSeconds(0, 600)).toBeNull();
    expect(expectedBlockSeconds(50, null)).toBeNull();
    expect(expectedBlockSeconds(50, 0)).toBeNull();
    expect(expectedBlockSeconds(Number.NaN, 600)).toBeNull();
  });

  it("is never under a block time, whatever the two measurements say", () => {
    expect(expectedBlockSeconds(900, 600)).toBe(60);
  });
});

describe("span", () => {
  it("says under a minute, minutes, hours, days and years", () => {
    expect(span(10)).toEqual({ unit: "under_a_minute" });
    expect(span(44)).toEqual({ unit: "under_a_minute" });
    expect(span(45)).toEqual({ unit: "minutes", count: 1 });
    expect(span(60 * 90)).toEqual({ unit: "minutes", count: 90 });
    expect(span(2 * 3600)).toEqual({ unit: "hours", count: 2 });
    expect(span(30 * 3600)).toEqual({ unit: "hours", count: 30 });
    expect(span(2 * 86_400)).toEqual({ unit: "days", count: 2 });
    expect(span(400 * 86_400)).toEqual({ unit: "days", count: 400 });
    expect(span(3 * 365 * 86_400)).toEqual({ unit: "years", count: 3 });
  });

  it("never says zero of a unit", () => {
    for (const s of [45, 59, 100, 7199, 7200, 172_799, 172_800, 63_071_999]) {
      const v = span(s);
      if (v.unit !== "under_a_minute") expect(v.count).toBeGreaterThanOrEqual(1);
    }
  });
});

describe("the launch notice", () => {
  const launch = { last_free_height: 4320, first_paid_height: 4321, blocks_left: 4221 };

  it("shows while the next block pays nothing, with the time to the first paid block", () => {
    expect(launchNotice({ height: 99, launch })).toEqual({ lastFree: 4320, firstPaid: 4321, seconds: 4221 * 60 });
    expect(launchNotice({ height: null, launch })).toEqual({ lastFree: 4320, firstPaid: 4321, seconds: 4221 * 60 });
    // The block after 4,319 is 4,320: still free.
    expect(launchNotice({ height: 4319, launch: { ...launch, blocks_left: 2 } })?.seconds).toBe(120);
  });

  it("is gone when the next block pays, or when nothing is left", () => {
    expect(launchNotice({ height: 4320, launch: { ...launch, blocks_left: 1 } })).toBeNull();
    expect(launchNotice({ height: 5000, launch })).toBeNull();
    expect(launchNotice({ height: 10, launch: { ...launch, blocks_left: 0 } })).toBeNull();
    expect(launchNotice({ height: 10, launch: null })).toBeNull();
  });
});

describe("the explorer link", () => {
  const hash = "ab".repeat(32);
  it("is the block's page, only for a whole lower-case hash and where there is an explorer", () => {
    expect(blockHref("https://explorer.lataris.com", hash)).toBe(`https://explorer.lataris.com/block/${hash}`);
    expect(blockHref("https://testnet-explorer.lataris.com", hash)).toBe(`https://testnet-explorer.lataris.com/block/${hash}`);
    expect(blockHref(null, hash)).toBeNull();
    expect(blockHref("https://explorer.lataris.com", "AB".repeat(32))).toBeNull();
    expect(blockHref("https://explorer.lataris.com", "ab")).toBeNull();
  });
});

describe("isOn", () => {
  it("is on while mining is asked for or running", () => {
    expect(isOn({ phase: "stopped", wanted: false })).toBe(false);
    expect(isOn({ phase: "error", wanted: false })).toBe(false);
    expect(isOn({ phase: "starting", wanted: true })).toBe(true);
    expect(isOn({ phase: "paused", wanted: true })).toBe(true);
    expect(isOn({ phase: "mining", wanted: false })).toBe(true);
  });
});

describe("looking for other nodes", () => {
  it("is said only while starting or reading headers, with no peer for a while", () => {
    expect(lookingForNodes({ phase: "syncing", peers: 0 }, NO_PEERS_AFTER_MS)).toBe(true);
    expect(lookingForNodes({ phase: "starting", peers: 0 }, NO_PEERS_AFTER_MS + 1)).toBe(true);
    expect(lookingForNodes({ phase: "starting", peers: 0 }, NO_PEERS_AFTER_MS - 1)).toBe(false);
    expect(lookingForNodes({ phase: "syncing", peers: 2 }, 10 * NO_PEERS_AFTER_MS)).toBe(false);
    for (const phase of ["mining", "paused", "stopped", "error"] as const) expect(lookingForNodes({ phase, peers: 0 }, 10 * NO_PEERS_AFTER_MS)).toBe(false);
  });
});

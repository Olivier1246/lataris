// A simulated phone for looking at the screens in a browser (`pnpm dev`, with `?demo=mining`, `syncing`, `hot`, `charging`,
// `saver` or `error`). Never part of a production build (backend.ts imports it in development only). Its texts are not
// the app's: the catalogue test does not read this file.
import type { Backend } from "./backend";
import type { Answer, Problem, Snapshot } from "./model";

const HASH = "ab".repeat(32);

/** A simulated phone: an hour of nothing then a miner that finds one block, for looking at the page in a browser. */
export function devBackend(): Backend {
  let snap: Snapshot = {
    phase: "stopped",
    sync: null,
    pause: null,
    error: null,
    wanted: false,
    hashrate_hs: 0,
    network_hashrate_hs: 4_200,
    height: 812,
    peers: 5,
    found: [],
    launch: { last_free_height: 4320, first_paid_height: 4321, blocks_left: 3509 },
    maturity_blocks: 1000,
    clock_offset_secs: null,
    settings: { payout_address: "", network: "main", threads: 2, charging_only: true, fast_mode: false, mining_on: false, resume_allowed: false, gave_up: false },
    limits: { max_threads: 4, fast_allowed: false, ram_mb: 5800 },
    network: "main",
    explorer: "https://explorer.lataris.com",
    notifications: true,
    background_allowed: false,
  };
  const problem = (p: Problem): Answer => ({ snapshot: snap, problem: p });
  const params = new URLSearchParams(typeof location === "undefined" ? "" : location.search);
  const demo = params.get("demo");
  if (demo !== null) {
    snap = { ...snap, settings: { ...snap.settings, payout_address: "lt1pqqqsyqcyq5rqwzqfpg9scrgwpugpzysnzs23v9ccrydpk8qarc0s3um0hy", mining_on: true }, wanted: true };
    if (demo === "mining") snap = { ...snap, phase: "mining", hashrate_hs: 84, found: [{ height: 790, hash: HASH, state: "in_chain" }, { height: 801, hash: "cd".repeat(32), state: "sent" }] };
    if (demo === "syncing") snap = { ...snap, phase: "syncing", sync: { height: 300, target: 812 } };
    if (demo === "hot") snap = { ...snap, phase: "paused", pause: "hot" };
    if (demo === "charging") snap = { ...snap, phase: "paused", pause: "not_charging" };
    if (demo === "saver") snap = { ...snap, phase: "paused", pause: "battery_saver" };
    if (demo === "clock") snap = { ...snap, phase: "clock_wrong", clock_offset_secs: -9000 };
    if (demo === "error") snap = { ...snap, phase: "error", error: "no peers answered", wanted: false };
  }
  return {
    status: async () => snap,
    start: async () => {
      if (snap.settings.payout_address === "") return problem("address_empty");
      snap = { ...snap, phase: "mining", wanted: true, hashrate_hs: snap.settings.threads * 42, settings: { ...snap.settings, mining_on: true } };
      return { snapshot: snap, problem: null };
    },
    stop: async () => {
      snap = { ...snap, phase: "stopped", wanted: false, hashrate_hs: 0, settings: { ...snap.settings, mining_on: false } };
      return { snapshot: snap, problem: null };
    },
    save: async (settings) => {
      if (settings.payout_address.trim() !== "" && !/^t?lt1/.test(settings.payout_address.trim())) return problem("address_invalid");
      snap = { ...snap, settings: { ...settings, mining_on: snap.settings.mining_on } };
      return { snapshot: snap, problem: null };
    },
    openBlock: async () => {},
    askBackground: async () => {
      snap = { ...snap, background_allowed: true };
    },
  };
}

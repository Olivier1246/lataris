// What the app's native side reports (src-tauri/src/controller.rs, `Snapshot`), and the figures the page works out from it.
// Pure functions: no phone and no DOM, so the tests run them as they are.

export type Phase = "stopped" | "starting" | "syncing" | "mining" | "paused" | "clock_wrong" | "error";
export type PauseReason = "not_charging" | "hot" | "battery_saver";
export type FoundState = "sent" | "in_chain" | "lost";
export type NetworkId = "main" | "devnet";

export interface Found {
  height: number;
  hash: string;
  state: FoundState;
}

export interface Launch {
  last_free_height: number;
  first_paid_height: number;
  blocks_left: number;
}

export interface Settings {
  payout_address: string;
  network: NetworkId;
  threads: number;
  charging_only: boolean;
  fast_mode: boolean;
  mining_on: boolean;
  /** The miner may come back by itself (after a reboot, an update, Android ending it): the app's own flag. */
  resume_allowed: boolean;
  /** Mining was turned off because the miner kept ending unexpectedly; until the next Start. */
  gave_up: boolean;
}

export interface Limits {
  max_threads: number;
  fast_allowed: boolean;
  ram_mb: number;
}

export interface Snapshot {
  phase: Phase;
  sync: { height: number; target: number } | null;
  pause: PauseReason | null;
  error: string | null;
  wanted: boolean;
  hashrate_hs: number;
  network_hashrate_hs: number | null;
  height: number | null;
  peers: number;
  found: Found[];
  launch: Launch | null;
  maturity_blocks: number;
  /** With phase `clock_wrong`: the phone's clock minus the network's, in seconds (above 0: ahead). */
  clock_offset_secs: number | null;
  settings: Settings;
  limits: Limits;
  /** The network the miner is on: `regtest` only in the emulator test's build. */
  network: "main" | "devnet" | "regtest";
  explorer: string | null;
  notifications: boolean;
  /** Whether the app may run in the background without Android's battery optimisation (Settings, "Background use"). */
  background_allowed: boolean;
}

/** What went wrong in a command (`Answer.problem`); the page words each itself. */
export type Problem = "address_empty" | "address_invalid" | "address_wrong_network" | "core" | "service" | "stop_unconfirmed";

export interface Answer {
  snapshot: Snapshot;
  problem: Problem | null;
}

/** The network's block time: one block a minute. */
export const BLOCK_SECONDS = 60;

/**
 * The expected time to a block at this phone's share of the network, in seconds: a block comes every 60 s for the
 * whole network, so a phone with the share s of it expects one in 60 / s seconds. Null while either rate is unknown or
 * the phone is not hashing.
 */
export function expectedBlockSeconds(mine: number, network: number | null): number | null {
  if (network === null || !(mine > 0) || !(network > 0)) return null;
  // A phone cannot hold more than all of it (the figures are measured at different moments).
  const share = Math.min(1, mine / network);
  return BLOCK_SECONDS / share;
}

/** A duration said as one count of one unit, rounded to what "about" can mean. */
export type Span = { unit: "under_a_minute" } | { unit: "minutes" | "hours" | "days" | "years"; count: number };

const MINUTE = 60;
const HOUR = 3600;
const DAY = 86_400;
const YEAR = 365 * DAY;

/** "About" a count of minutes (up to two hours), hours (up to two days), days (up to two years), then years. */
export function span(seconds: number): Span {
  if (seconds < 45) return { unit: "under_a_minute" };
  if (seconds < 2 * HOUR) return { unit: "minutes", count: Math.max(1, Math.round(seconds / MINUTE)) };
  if (seconds < 2 * DAY) return { unit: "hours", count: Math.round(seconds / HOUR) };
  if (seconds < 2 * YEAR) return { unit: "days", count: Math.round(seconds / DAY) };
  return { unit: "years", count: Math.round(seconds / YEAR) };
}

/**
 * The launch notice's figures: shown while the next block (the height after the chain's) still pays nothing, and while
 * the core says how many blocks are left. Null when rewards have started (or nothing is known).
 */
export function launchNotice(snapshot: Pick<Snapshot, "height" | "launch">): { lastFree: number; firstPaid: number; seconds: number } | null {
  const l = snapshot.launch;
  if (l === null || l.blocks_left <= 0) return null;
  if (snapshot.height !== null && snapshot.height + 1 > l.last_free_height) return null;
  return { lastFree: l.last_free_height, firstPaid: l.first_paid_height, seconds: l.blocks_left * BLOCK_SECONDS };
}

/** The page of a block in the explorer (the app opens it in the browser), or null where there is no explorer. */
export function blockHref(explorer: string | null, hash: string): string | null {
  return explorer !== null && /^[0-9a-f]{64}$/.test(hash) ? `${explorer}/block/${hash}` : null;
}

/** Whether the miner is doing something the person can stop: on, or asked to be. */
export function isOn(snapshot: Pick<Snapshot, "phase" | "wanted">): boolean {
  return snapshot.wanted || (snapshot.phase !== "stopped" && snapshot.phase !== "error");
}

/** How long without a single peer before the page says it is looking for other nodes (a connection takes a few seconds). */
export const NO_PEERS_AFTER_MS = 20_000;

/** Whether to say "Looking for other nodes…": the miner is starting or reading headers, has no peer, and has had none for a while. */
export function lookingForNodes(snapshot: Pick<Snapshot, "phase" | "peers">, noPeersForMs: number): boolean {
  return (snapshot.phase === "starting" || snapshot.phase === "syncing") && snapshot.peers === 0 && noPeersForMs >= NO_PEERS_AFTER_MS;
}

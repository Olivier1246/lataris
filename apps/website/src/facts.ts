// What the pages say about the repository, each claim with the document it comes from and the words there
// that support it, and the measured figures the pages show. facts.test.ts reads every document named here
// and fails when the supporting words are gone, so a page cannot keep a claim or a figure its source
// dropped. Plain data only.

/** The state a claim describes: built and working, being built, or written down as a draft only. */
export type FactState = "done" | "progress" | "draft";

/** A claim a page makes, and where the repository says so. `quote` must appear in `doc` (whitespace runs
 * and line breaks count as one space), and, when `section` is given, under that heading of `doc` (before the
 * next heading of the same level): the part of the document that reports the result, not its introduction. */
export interface DocStatus {
  status: FactState;
  doc: string;
  quote: string;
  section?: string;
}

/** The claims the pages make about what exists. */
export const STATUS = {
  pruning: {
    status: "done",
    doc: "docs/NODE.md",
    quote: "`--prune <MiB>` deletes old block and undo files once they take more than that",
  },
  onlynet: {
    status: "done",
    doc: "docs/RPC.md",
    quote: "onlynet (the networks dialled, `[]` for all, [P2P-26])",
  },
  onionbind: {
    status: "done",
    doc: "docs/RPC.md",
    quote: "onionaddress (the `--onionbind` listener, or null, [P2P-27])",
  },
  asmap: {
    status: "done",
    doc: "docs/NODE.md",
    quote: "`--asmap <file>` groups peers by autonomous system instead of /16 and /32 prefixes",
  },
  txoutproof: {
    status: "done",
    doc: "docs/RPC.md",
    quote: "| `gettxoutproof` | [txids], blockhash? | hex proof that the transactions (at most 100) are in one block (SPEC [RPC-1])",
  },
  desktopInstallers: {
    // The download block: a .deb and an AppImage in every release, listed in its SHA256SUMS.
    status: "done",
    doc: "docs/DESKTOP.md",
    section: "### Installers (Linux: `.deb` and AppImage)",
    quote: "The installers are part of every release",
  },
  desktopNetworks: {
    status: "done",
    doc: "docs/DESKTOP.md",
    quote: "The app offers main, Testnet and, for developers, regtest. A new install starts on main",
  },
  cpuMiner: {
    status: "done",
    doc: "docs/MINING.md",
    quote: "There is no GPU miner: RandomX is built from the operations CPUs do best.",
  },
  pool: {
    status: "done",
    doc: "docs/POOL.md",
    quote: "Version 2 of the protocol is what `bins/ltr-pool` (the pool) and `ltr-miner --pool` (a miner) implement today",
  },
  poolPayouts: {
    // Paid by the operator, by hand: the site says so and claims no automatic payouts.
    status: "done",
    doc: "docs/POOL.md",
    section: "### 8.3 Paying out",
    quote: "The operator pays from the pool's wallet",
  },
  publicPool: {
    status: "done",
    doc: "contrib/deploy/README.md",
    quote: "ltr-miner --network devnet --pool testnet-pool.lataris.com:47450",
  },
  sdk: {
    // Used from the repository: no package index.
    status: "done",
    doc: "docs/SDK.md",
    quote: "the package is `private` and not published.",
  },
  pos: {
    status: "done",
    doc: "docs/POS.md",
    section: "## Tests",
    quote: "`scripts/heavy.sh pnpm --filter @ltr/pos e2e` | Playwright against real processes (`e2e/setup.ts`): `latarisd` on regtest, two `ltr-walletd`",
  },
  faucet: {
    status: "done",
    doc: "docs/TESTNET.md",
    quote: "`ltr-faucet` pays a fixed amount (1 LTR by default) to the address you give.",
  },
  testnetSeeds: {
    status: "done",
    doc: "docs/TESTNET.md",
    quote: "latarisd looks up the testnet's three DNS seeds, `seed1.lataris.com`, `seed2.lataris.com` and `seed3.lataris.com`",
  },
  publicServices: {
    status: "done",
    doc: "docs/TESTNET.md",
    quote: "the faucet at faucet.lataris.com (also testnet-faucet.lataris.com), the web\n  wallet at testnet-wallet.lataris.com, a mining pool at testnet-pool.lataris.com",
  },
  joinScript: {
    status: "done",
    doc: "docs/TESTNET.md",
    section: "## Joining",
    quote: "script starts the node in the background with its data in `~/.lataris/devnet`",
  },
  testnetMining: {
    status: "done",
    doc: "docs/TESTNET.md",
    section: "## What exists and what does not",
    quote: "**Mining** is open to anyone with `ltr-miner`",
  },
  ci: {
    // CI runs on GitHub-hosted runners: the Developers page names scripts/check.sh as the gate it runs.
    status: "done",
    doc: "docs/TESTING.md",
    quote: "`.github/workflows/check.yml` runs on every push and pull request, on GitHub-hosted runners",
  },
  slhDsa: {
    status: "done",
    doc: "docs/adr/0016-hash-based-and-hybrid-outputs.md",
    quote: "**implemented, active on regtest only**",
  },
  savingsAddresses: {
    status: "done",
    doc: "docs/adr/0020-savings-output-addresses.md",
    quote: "Status: **accepted**",
  },
  rescueGroundwork: {
    // The rescue rule is a draft: the pages call it one, and the key derivation that makes it possible is in place.
    status: "draft",
    doc: "docs/adr/0015-hash-preimage-rescue.md",
    quote: "The rule stays **dormant**: nothing in consensus changes now.",
  },
  lostSeedFrozen: {
    status: "done",
    doc: "docs/adr/0015-hash-preimage-rescue.md",
    quote: "open questions 1 and 2 decided the same day (frozen; D = 1,440)",
  },
  launchPeriod: {
    status: "done",
    doc: "docs/LAUNCH.md",
    quote: "The first 4,320 blocks (about 3 days) pay no subsidy, and for the first 43,200 blocks (about 30 days) the difficulty half-life is one hour, not two days ([SUBSIDY-1], [DIFF-1], ADR 0013).",
  },
  mainLaunch: {
    // The FAQ and the monetary policy page: main starts at its genesis time, from a block made at launch.
    status: "done",
    doc: "docs/LAUNCH.md",
    quote: "Main's genesis block carries the launch time and a headline quoting the latest Bitcoin block when the launch ceremony ran, so nobody could know it, or mine after it, before then.",
  },
  genesisCeremony: {
    status: "done",
    doc: "docs/GENESIS.md",
    quote: "Main's real genesis is made on launch day by the ceremony below, the first step of the launch",
  },
  programsDefaultMain: {
    // The pages say that the programs start on main: the command lines on Run a node, Mining and Wallets add no
    // --network flag.
    status: "done",
    doc: "docs/LAUNCH.md",
    quote: "run main unless given `--network testnet` or `--network regtest`",
  },
  faucetTestnetOnly: {
    status: "done",
    doc: "docs/LAUNCH.md",
    quote: "`ltr-faucet` runs the testnet and refuses main.",
  },
  mainSeeds: {
    status: "done",
    doc: "docs/LAUNCH.md",
    quote: "DNS seeds `seed1.lataris.com`, `seed2.lataris.com` and `seed3.lataris.com`, the same servers as the testnet's, on main's port 47333",
  },
  swapsApps: {
    status: "done",
    doc: "docs/SWAPS.md",
    quote: "Swaps run in the desktop and Android apps (the browser wallet only links to them), on main as on the testnet.",
  },
  desktopSwapsMain: {
    status: "done",
    doc: "docs/DESKTOP.md",
    quote: "On main the app starts with three Bitcoin main-network servers",
  },
  swapEngineNoCustody: {
    status: "done",
    doc: "docs/SWAPS.md",
    quote: "without anyone holding both sides. Both coins are locked to one SHA-256 hash; revealing the secret to take one coin lets the other side take the other; if anything stops, each side takes its own coins back after a timeout.",
  },
  swapQuote: {
    status: "done",
    doc: "docs/SWAPS.md",
    quote: "The app asks a maker for a quote (valid 60 s)",
  },
  swapRestore: {
    status: "done",
    doc: "docs/SWAPS.md",
    quote: "`Engine::restore` rebuilds every swap from the words and the chains",
  },
  swapPairsNotOpen: {
    status: "done",
    doc: "docs/DESKTOP.md",
    quote: "the Swap tab shows ETH and USDC as not open on this network",
  },
  mainFairLaunch: {
    status: "done",
    doc: "docs/LAUNCH.md",
    quote: "No premine, no founder reward, no token sale, no allocation of any kind. Every coin is mined",
  },
  mainBlockGate: {
    status: "done",
    doc: "docs/GENESIS.md",
    quote: "no node accepts a main block more than two hours before the genesis time",
  },
  signerChange: {
    status: "done",
    doc: "docs/SIGNER.md",
    quote: "test `the_signer_judges_change_by_its_own_keys` in `crates/ltr-wallet/tests/wallet.rs`",
  },
  honestConfirmations: {
    status: "done",
    doc: "docs/WALLET.md",
    quote: "and that confirmations are never final.",
  },
  webSignIn: {
    status: "done",
    doc: "docs/WALLET.md",
    quote: "`token` for one web sign-in within `expires_in` (600) seconds (command line only; `weburl` uses it)",
  },
  feeBumping: {
    status: "done",
    doc: "docs/WALLET.md",
    quote: "replaces a pending payment of this wallet with the same payment at a higher fee rate ([POL-6]), under the fee cap",
  },
  watchOnly: {
    status: "done",
    doc: "docs/WALLET.md",
    quote: "adds a later export to a watch-only wallet; keys it has are skipped",
  },
  paymentRequests: {
    status: "done",
    doc: "docs/WALLET.md",
    quote: "a payment request on a fresh receive address (SPEC [WAL-8])",
  },
  miningHeader: {
    status: "done",
    doc: "docs/adr/0017-mining-hardware-compatibility.md",
    quote: "Merged mining (C, ADR 0014) is not pursued; it would bring the rentable ASIC fleet in.",
  },
} as const satisfies Record<string, DocStatus>;

/** Hash rates of `ltr-miner`, as docs/MINING.md §5 measured them: one run each, on one laptop. */
export const MINING_MACHINE = {
  doc: "docs/MINING.md",
  machine: "a laptop with an AMD Ryzen 5 5600H (6 cores, 12 threads, 16 MB L3), on AC power, Linux 7.1.5 (Kali)",
  date: "2026-12-11",
} as const;

export interface HashRate {
  /** Threads and mode. */
  device: string;
  /** The memory the mode needs. */
  driver: string;
  rate: string;
  command: string;
}

export const HASH_RATES: readonly HashRate[] = [
  { device: "12 threads, fast mode", driver: "2.1 GB", rate: "1.68 kH/s", command: "--bench 20 --threads 12 --mode fast" },
  { device: "8 threads, fast mode", driver: "2.1 GB", rate: "1.81 kH/s", command: "--bench 20 --threads 8 --mode fast" },
  { device: "1 thread, fast mode", driver: "2.1 GB", rate: "0.58 kH/s", command: "--bench 20 --threads 1 --mode fast" },
  { device: "12 threads, light mode", driver: "256 MB", rate: "0.41 kH/s", command: "--bench 20 --threads 12 --mode light" },
  { device: "1 thread, light mode", driver: "256 MB", rate: "0.07 kH/s", command: "--bench 20 --threads 1 --mode light" },
];

/** docs/BENCHMARKS.md, "Worst-case blocks": a block filled with one kind of spend, verified cold. */
export interface WorstCase {
  /** The row's label in the single-thread table. */
  label: string;
  /** The row's label in the other two tables. */
  short: string;
  /** Weight units, as a number: the page groups it with the kit's formatter. */
  weight: number;
  mlDsa: number;
  slhDsa: number;
  /** Milliseconds, one thread, SHA extensions, cache cold. */
  cold: string;
  /** Milliseconds, one thread, cache warm. */
  warm: string;
  /** Milliseconds, every core (12 threads), cache cold. */
  allCores: string;
  /** Milliseconds, one thread, software SHA-256, cache cold. */
  softCold: string;
}

export const BENCH_MACHINE = {
  doc: "docs/BENCHMARKS.md",
  machine: "AMD Ryzen 5 5600H (Zen 3, family 25 model 80), 6 cores and 12 threads",
  date: "2026-12-06",
} as const;

export const WORST_CASE: readonly WorstCase[] = [
  {
    label: "(a) P2PQH, 1-in-2-out",
    short: "(a) P2PQH, 1-in-2-out",
    weight: 798_217,
    mlDsa: 137,
    slhDsa: 0,
    cold: "38.2",
    warm: "4.4",
    allCores: "9.8",
    softCold: "39.8",
  },
  {
    label: "(a2) P2PQH, 4-in-1-out",
    short: "(a2) P2PQH, 4-in-1-out",
    weight: 790_573,
    mlDsa: 144,
    slhDsa: 0,
    cold: "37.5",
    warm: "3.7",
    allCores: "10.3",
    softCold: "40.4",
  },
  {
    label: "(b) P2PQMS 16-of-16, 1-in-2-out",
    short: "(b) P2PQMS 16-of-16",
    weight: 763_915,
    mlDsa: 144,
    slhDsa: 0,
    cold: "36.0",
    warm: "3.2",
    allCores: "11.3",
    softCold: "39.5",
  },
  {
    label: "(c) P2SLH, 1-in-2-out",
    short: "(c) P2SLH",
    weight: 794_707,
    mlDsa: 0,
    slhDsa: 94,
    cold: "20.8",
    warm: "3.7",
    allCores: "5.5",
    softCold: "53.1",
  },
  {
    label: "(d) hybrid, 1-in-2-out",
    short: "(d) hybrid",
    weight: 796_173,
    mlDsa: 58,
    slhDsa: 58,
    cold: "27.3",
    warm: "3.7",
    allCores: "6.9",
    softCold: "48.9",
  },
];

/** One signature verified directly, microseconds (docs/BENCHMARKS.md, "One signature"). */
export const RAW_VERIFY = {
  mlDsa: { sha: "221.6", soft: "221.0" },
  slhDsa: { sha: "185.0", soft: "502.1" },
} as const;

/** What the swaps guide states about a swap (docs/SWAPS.md, "A swap, step by step"). */
export const SWAP = { quoteSeconds: 60 } as const;

/** The main network's genesis block (docs/GENESIS.md; params.rs and contrib/genesis/main-result.json pin it). Until
 * the launch ceremony it is provisional (params.rs `MAIN_GENESIS_PROVISIONAL`): the pages then show no start time,
 * message or hash, since the ceremony replaces them. The ceremony rewrites these lines. */
export const MAIN_GENESIS = {
  hash: "75f5b57a0d93c2923dcaae0871db05f7d66de283978a38fb13a77ddd51df3278",
  time: 1_797_261_270,
  message: "Lataris genesis 2026-12-14: Bitcoin block 980153 100d9058aeed6072aea824c0514ba8d",
  provisional: false,
  /** The command that prints it on a running node of main (the default network). */
  command: "lataris-cli getblockhash 0",
} as const;

/** The testnet (the devnet network, shared): what docs/TESTNET.md gives beyond SPEC §6.1. */
export const TESTNET = {
  walletPort: 47434,
  explorerPort: 47435,
  faucetPort: 47437,
  genesis: "dbcd246cb4b8a7b5b1858684ec328938f49e3db4377e05397bdfd246aaeb9f66",
  faucet: {
    amountLtr: "1",
    powBits: 22,
    perAddress: 1,
    perNetwork: 3,
    hourlyBudgetLtr: "30",
    batchMax: 50,
  },
} as const;

/** docs/DESKTOP.md, the installers' table: the Linux installers a release holds, and the newest glibc each
 * needs (the .deb's own programs; the AppImage's bundled libraries). */
export const DESKTOP_INSTALLERS = {
  deb: { file: "Lataris_0.1.0_amd64.deb", glibc: "2.34" },
  appImage: { file: "Lataris_0.1.0_amd64.AppImage", glibc: "2.35" },
} as const;

/** The versions the download block states, as numbers: each language writes the sentence around them
 * (catalogue key `dd.linux.caption`). */
export const DESKTOP_MIN = { glibc: "2.35", ubuntu: "22.04", debian: "12" } as const;

/** What the download block states the desktop app needs (English): the newer of the two installers' glibc, and the
 * systems docs/DESKTOP.md names for it. */
export const DESKTOP_REQUIREMENTS = "64-bit Linux with glibc 2.35 or newer (Ubuntu 22.04 or newer, Debian 12 or newer)";

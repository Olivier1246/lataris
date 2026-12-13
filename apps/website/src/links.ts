// The addresses the site links to outside its own pages: the public repository on GitHub, the main network's
// wallet and explorer, and the public testnet's services. Documentation files are linked through sources.ts
// (SOURCE_BASE), not from here.

/** The public repository. */
export const REPO_URL = "https://github.com/lataris-network/lataris";

/** Every release (the files of the desktop app's own version are linked from release.ts). */
export const RELEASES_URL = `${REPO_URL}/releases`;

/** The project's discussions, the community's place to ask and answer. */
export const COMMUNITY_URL = `${REPO_URL}/discussions`;

/** The main network's wallet in the browser. */
export const WEB_WALLET_URL = "https://wallet.lataris.com";

/** The Testnet's wallet in the browser, for test coins (docs/TESTNET.md, contrib/deploy/README.md). */
export const TESTNET_WALLET_URL = "https://testnet-wallet.lataris.com";

/** The main network's explorer. */
export const MAIN_EXPLORER_URL = "https://explorer.lataris.com/";

/** The DNS seeds both networks look up (docs/LAUNCH.md): each network dials them on its own port. */
export const SEEDS = ["seed1.lataris.com", "seed2.lataris.com", "seed3.lataris.com"] as const;

/** GitHub's private vulnerability reporting for the repository. */
export const REPORT_VULNERABILITY_URL = `${REPO_URL}/security/advisories/new`;

/** The public testnet's services, as contrib/deploy/site.env names their hosts. The testnet's explorer has a
 * host of its own, so that explorer.lataris.com is the main network's. */
export const TESTNET_SERVICES = {
  explorer: "https://testnet-explorer.lataris.com/",
  wallet: TESTNET_WALLET_URL,
  faucet: "https://faucet.lataris.com/",
  pool: { host: "testnet-pool.lataris.com", port: 47450 },
  seeds: SEEDS,
} as const;

const env = import.meta.env as Record<string, unknown> | undefined;
const explorer = env?.VITE_LTR_EXPLORER_URL;

/** Where the Explorer links go: the explorer the build names (scripts/release-env.sh sets
 * https://explorer.lataris.com/), else the main network's. */
export const EXPLORER_URL: string = typeof explorer === "string" && explorer.trim() !== "" ? explorer.trim() : MAIN_EXPLORER_URL;

// The browser build's network, fixed when it is built (VITE_WALLET_NETWORK, vite.config.ts): `main` for
// wallet.lataris.com, else the public test network, whose identifier is `devnet` (testnet-wallet.lataris.com).
// The wallet core is built for the same network (scripts/build-wallet-wasm.sh), and the build refuses another.

/** This build's network: `main`, or `devnet` (shown as Testnet). */
export const BROWSER_NETWORK: "main" | "devnet" = import.meta.env.VITE_WALLET_NETWORK === "main" ? "main" : "devnet";

/** Whether this build is the public test network's, with its faucet and test coins. */
export const ON_TESTNET = BROWSER_NETWORK === "devnet";

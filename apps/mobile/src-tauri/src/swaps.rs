//! Swaps in the app (docs/SWAPS.md; docs/ANDROID.md, "Swaps"): the wallet service's swap runtime,
//! as on the desktop, with the light client's fee rate from the wallet service.
//!
//! - **Bitcoin**: on the testnet, two signet Esplora servers of independent operators; none on
//!   regtest (its Bitcoin is the developer's own) or main (no swaps there).
//! - **Ethereum** (the ETH and USDC pairs): on the testnet, three Sepolia JSON-RPC operators, and the
//!   `SwapLock` deployment the release pins (`ltr_swap::eth::release`). None is pinned yet, so the
//!   pairs show as not open until there is one. The user's Ethereum address is asked on the swap
//!   screen when a swap starts (`startswap`'s `eth_address`).
//! - **Lataris fees** (security review C, L9): the light client sees no mempool, so it asks the
//!   wallet service for its fee rate ([`fee_oracle`]; ltr-light's `fees`: bounded by the relay
//!   floor and the wallet's cap, a fallback of ten times the floor while it does not answer). With
//!   that rate a swap's lock, claims and refunds can outbid congestion, so the runtime is built
//!   with `lataris_fee_estimates` on.
//!
//! These are the desktop app's values (`apps/desktop/src-tauri/src/config.rs`); a test checks them
//! against its source, so the two apps cannot drift apart. The app has no Settings screen for
//! them: a change comes with a release.

use std::sync::Arc;

use ltr_light::fees::{FeeOracle, FeePolicy, Fetch};
use ltr_primitives::Network;
use ltr_swap::http::{Http, Request, Response, UreqHttp};
use ltr_wallet_api::swap::config::DEFAULT_STEP;
use ltr_wallet_api::swap::{BitcoinSources, EthereumSources, SwapConfig};

/// The Bitcoin signet servers the testnet's swaps read: two Esplora APIs of independent
/// operators (mempool.space and Blockstream), the desktop app's defaults.
pub const TESTNET_SWAP_ESPLORA: [&str; 2] = [
    "https://mempool.space/signet/api",
    "https://blockstream.info/signet/api",
];

/// The Sepolia JSON-RPC servers the testnet's Ethereum pairs read: three public endpoints of
/// independent operators (Allnodes' `PublicNode`, Tenderly and Automata's 1RPC), the desktop app's
/// defaults; three, so the medians of fees and estimates are a real middle (review E, M1).
pub const TESTNET_SWAP_ETH_RPC: [&str; 3] = [
    "https://ethereum-sepolia-rpc.publicnode.com",
    "https://sepolia.gateway.tenderly.co",
    "https://1rpc.io/sepolia",
];

/// The testnet's wallet service (`ltr-explorer --wallet-api`, served on the browser wallet's own
/// origin; docs/EXPLORER.md, "The wallet service"): the light client reads its `GET /fees`.
pub const TESTNET_WALLET_SERVICE: &str = "https://wallet.lataris.com/api/wallet/v1";

fn testnet_only(network: Network, urls: &[&str]) -> Vec<String> {
    match network {
        Network::Devnet => urls.iter().map(|u| (*u).to_owned()).collect(),
        Network::Main | Network::Regtest => Vec::new(),
    }
}

/// The wallet services the light client asks for its fee rate on `network`: the testnet's own;
/// none on regtest and main (the rate is then the fallback).
pub fn wallet_services(network: Network) -> Vec<String> {
    testnet_only(network, &[TESTNET_WALLET_SERVICE])
}

/// The swap settings of the app's wallet service on `network`.
pub fn config(network: Network) -> SwapConfig {
    let esplora = testnet_only(network, &TESTNET_SWAP_ESPLORA);
    SwapConfig {
        bitcoin: if esplora.is_empty() {
            BitcoinSources::None
        } else {
            BitcoinSources::Esplora(esplora)
        },
        ethereum: EthereumSources {
            rpc: testnet_only(network, &TESTNET_SWAP_ETH_RPC),
            // None: the swap runtime uses the release's own pin (`ltr_swap::eth::release`), as the
            // desktop app does; the Ethereum pairs stay unavailable until the release pins an address.
            deployment: None,
        },
        makers: Vec::new(),
        step_every: DEFAULT_STEP,
        lataris_fee_estimates: true,
    }
}

/// The light client's fee rate source on `network`: the wallet service, over HTTPS.
pub fn fee_oracle(network: Network) -> FeeOracle {
    FeeOracle::new(
        wallet_services(network),
        https_fetch(),
        FeePolicy::default(),
    )
}

/// A GET of an `https://` URL through `ltr-swap`'s client (rustls, the Mozilla roots, no
/// redirect followed); anything else is refused before a connection is made.
fn https_fetch() -> Fetch {
    let http = UreqHttp::new(false);
    Arc::new(move |url: &str| {
        http.send(&Request::get(url))
            .and_then(Response::ok)
            .map_err(|e| e.to_string())
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use ltr_wallet_api::swap::BitcoinSources;

    /// The desktop app's swap settings, as its source writes them.
    const DESKTOP_CONFIG: &str = include_str!("../../../desktop/src-tauri/src/config.rs");

    fn owned(urls: &[&str]) -> Vec<String> {
        urls.iter().map(|u| (*u).to_owned()).collect()
    }

    #[test]
    fn the_testnet_reads_bitcoin_from_two_signet_servers_of_different_operators() {
        assert_eq!(
            config(Network::Devnet).bitcoin,
            BitcoinSources::Esplora(owned(&TESTNET_SWAP_ESPLORA))
        );
    }

    #[test]
    fn the_testnet_reads_ethereum_from_three_sepolia_operators_and_pins_no_deployment_yet() {
        let c = config(Network::Devnet);
        assert_eq!(c.ethereum.rpc, owned(&TESTNET_SWAP_ETH_RPC));
        // Unavailable until the release pins one, as on the desktop.
        assert_eq!(c.ethereum.deployment, None);
    }

    #[test]
    fn regtest_and_main_have_no_swap_source() {
        for network in [Network::Regtest, Network::Main] {
            let c = config(network);
            assert_eq!(c.bitcoin, BitcoinSources::None, "{network:?}");
            assert!(c.ethereum.rpc.is_empty(), "{network:?}");
            assert_eq!(c.ethereum.deployment, None, "{network:?}");
        }
    }

    #[test]
    fn swaps_run_with_the_light_client_s_fee_rate() {
        // Review C, L9 is met by the wallet service's fee rate (ltr-light's fees, docs/ANDROID.md).
        for network in [Network::Devnet, Network::Regtest] {
            assert!(config(network).lataris_fee_estimates, "{network:?}");
        }
    }

    #[test]
    fn the_sources_are_the_desktop_app_s() {
        for url in TESTNET_SWAP_ESPLORA.iter().chain(&TESTNET_SWAP_ETH_RPC) {
            assert!(
                DESKTOP_CONFIG.contains(&format!("\"{url}\"")),
                "the desktop app does not name {url}"
            );
        }
    }

    #[test]
    fn the_fee_rate_comes_from_the_wallet_service_over_https() {
        assert_eq!(
            wallet_services(Network::Devnet),
            vec![TESTNET_WALLET_SERVICE.to_owned()]
        );
        assert!(TESTNET_WALLET_SERVICE.starts_with("https://"));
        // Regtest has none: its rate is the fallback.
        assert_eq!(wallet_services(Network::Regtest), Vec::<String>::new());
        assert_eq!(wallet_services(Network::Main), Vec::<String>::new());
    }

    #[test]
    fn the_fee_fetch_refuses_plain_http() {
        let e = https_fetch()("http://wallet.example/api/wallet/v1/fees").unwrap_err();
        assert!(e.contains("not https"), "{e}");
    }
}

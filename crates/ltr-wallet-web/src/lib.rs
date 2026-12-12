//! The browser wallet's core (`wallet.lataris.com`, ADR 0021, docs/WALLET.md "The browser wallet").
//!
//! [`VaultCore`] is the wallet of one browser vault ([WAL-14]): `ltr-wallet` over sealed rows the
//! host keeps in `IndexedDB`, the shared method bodies of `ltr-wallet-api`, and the wallet service
//! (`/api/wallet/v1/*` of `ltr-explorer`) as its view of the chain, asked by the host
//! (sans-IO: the core says what to ask and takes the answers). It does no I/O. In a browser it
//! runs in a dedicated Web Worker behind [`wasm`]'s bindings; the seed, the keys, the rows' key
//! and the decrypted rows never leave it.
//!
//! **One network per build.** The network is fixed when the crate is built ([`NETWORK`]): the main
//! network with the `main` feature (`wallet.lataris.com`), the public test network without it
//! (`Network::Devnet`, `testnet-wallet.lataris.com`). There is no argument that chooses another;
//! create, restore, open, import and the service's genesis check refuse anything else. The
//! end-to-end tests build with the `test-net` feature (regtest), which a release never has.
#![forbid(unsafe_code)]

#[cfg(all(feature = "main", feature = "test-net"))]
compile_error!("the browser wallet builds for one network: `main` or `test-net`, not both");

pub mod host;
pub mod service;
pub mod vault;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub mod wasm;

pub use crate::vault::{BROWSER_METHODS, Code, CoreError, VaultCore};

use ltr_primitives::Network;

/// The one network this build's vaults are on: the main network.
#[cfg(all(feature = "main", not(feature = "test-net")))]
pub const NETWORK: Network = Network::Main;
/// The one network this build's vaults are on: the public test network.
#[cfg(not(any(feature = "main", feature = "test-net")))]
pub const NETWORK: Network = Network::Devnet;
/// The one network this build's vaults are on: regtest, for the end-to-end tests only.
#[cfg(feature = "test-net")]
pub const NETWORK: Network = Network::Regtest;

//! What a release pins of each network's `SwapLock` (review E, L5): the runtime code hash of the
//! build `contracts/evm/script/DeploySwapLock.s.sol` deploys there (its allowlist and per-lock
//! caps are immutables, so the hash pins them too; the contract's address is not part of it), and,
//! once the owner has deployed it, the address and the deployment's block. A deployment named in
//! a settings file must run the pinned code (and be at the pinned address once there is one), so
//! a hand-edited file cannot point the wallet at another contract.
//!
//! Sepolia's code hash is that of the script's default caps (1 ETH and 1,000 USDC per lock),
//! checked by `contracts/evm/test/DeploySwapLock.t.sol`. A deployment with other caps needs a new
//! release. The main network has none: its caps are chosen at deployment.

use crate::eth::{Address, Asset, Deployment, EvmNetwork, SEPOLIA_USDC};

/// One network's pin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pin {
    /// `keccak256` of the runtime code.
    pub code_hash: [u8; 32],
    /// The contract's address and the deployment's block, once deployed.
    pub deployed: Option<(Address, u64)>,
}

/// The runtime code hash of the script's Sepolia build.
pub const SEPOLIA_CODE_HASH: [u8; 32] = [
    0x8d, 0xd1, 0x57, 0x9b, 0x33, 0xef, 0x5b, 0x70, 0xc0, 0xd4, 0xf3, 0x59, 0x5e, 0x13, 0xbf, 0x4e,
    0xc9, 0xd0, 0x55, 0x46, 0x60, 0xf9, 0x5e, 0xbf, 0xca, 0x55, 0x72, 0x46, 0xbf, 0x1f, 0x76, 0x93,
];

/// The pin of `network` (none for main or a local anvil).
pub const fn pin(network: EvmNetwork) -> Option<Pin> {
    match network {
        EvmNetwork::Sepolia => Some(Pin {
            code_hash: SEPOLIA_CODE_HASH,
            // Not deployed yet: the owner runs the deploy script, and its address and block go
            // here (the Ethereum pairs stay unavailable until then).
            deployed: None,
        }),
        EvmNetwork::Mainnet | EvmNetwork::Anvil => None,
    }
}

/// The release's own deployment of `network`, with the block its logs are searched from, once
/// there is one.
pub fn pinned_deployment(network: EvmNetwork) -> Option<(Deployment, u64)> {
    let p = pin(network)?;
    let (contract, from_block) = p.deployed?;
    let tokens = match network {
        EvmNetwork::Sepolia => vec![(Asset::Usdc, SEPOLIA_USDC)],
        EvmNetwork::Mainnet | EvmNetwork::Anvil => Vec::new(),
    };
    Some((
        Deployment {
            network,
            contract,
            code_hash: p.code_hash,
            tokens,
        },
        from_block,
    ))
}

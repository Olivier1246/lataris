//! The swap engine's Lataris fees on the light client, as the Android app runs them: a swap's
//! lock is funded, and its claims and refunds (tree-leaf spends) are priced, at the wallet
//! service's rate ([`ltr_light::fees`]), not at the relay floor. No node is needed: the light
//! client here connects nowhere.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::Duration;

use ltr_light::fees::{FeeOracle, FeePolicy, Fetch};
use ltr_light::{Light, LightConfig, LightNode};
use ltr_primitives::Network;
use ltr_swap::lataris::LatarisChain;
use ltr_swap::lataris::node::{LatarisWallet, NodeLataris};
use ltr_wallet::file::KdfParams;
use ltr_wallet::{Wallet, WalletOptions};
use ltr_wallet_api::Host;
use ltr_wallet_api::swap::glue::{HostNode, WalletFunds};
use ltr_walletd::service::{Service, ServiceConfig};

/// A swap's Lataris side as the swap runtime makes it: the engine's chain and the wallet's funds
/// over a wallet service with a wallet, on `node`. The service is returned too: both hold it
/// weakly.
fn swap_chain(
    dir: &std::path::Path,
    node: LightNode,
) -> (Arc<Service>, NodeLataris, Arc<WalletFunds>) {
    let options = WalletOptions {
        kdf: KdfParams::INSECURE_TEST,
        lookahead: 20,
        allow_weak_kdf: false,
        encrypt_db: false,
    };
    let cfg = ServiceConfig {
        network: Network::Regtest,
        dir: dir.to_owned(),
        options,
        poll: Duration::from_secs(60),
    };
    let svc = Arc::new(Service::open(cfg, node).unwrap());
    // Made here rather than by `createwallet`, which waits for the light client's first scan.
    let words = ltr_wallet::Mnemonic::from_entropy(&[5; 32]);
    svc.install(
        Wallet::create(dir, Network::Regtest, "a password", &words, "", 0, options).unwrap(),
    );
    let host: Arc<dyn Host> = svc.clone();
    let funds = Arc::new(WalletFunds::new(
        Arc::downgrade(&host),
        svc.wallet().unwrap(),
    ));
    let chain = NodeLataris::with_wallet(
        Arc::new(HostNode::new(Arc::downgrade(&host))),
        Network::Regtest,
        funds.clone(),
        0,
    );
    (svc, chain, funds)
}

fn offline(dir: &std::path::Path) -> Arc<Light> {
    let mut cfg = LightConfig::new(Network::Regtest, dir);
    cfg.dns_seeds.clear();
    cfg.fixed_seeds.clear();
    Arc::new(Light::start(cfg).unwrap())
}

#[test]
fn a_swap_s_lataris_side_pays_the_wallet_service_s_rate() {
    let tmp = tempfile::tempdir().unwrap();
    let fetch: Fetch = Arc::new(|_: &str| {
        Ok(br#"{"estimated":true,"floor":1,"fast":40,"normal":25,"slow":3}"#.to_vec())
    });
    let fees = FeeOracle::new(
        vec!["https://wallet.example/api/wallet/v1".into()],
        fetch,
        FeePolicy::default(),
    );
    let light = offline(&tmp.path().join("light"));
    let (_svc1, priced, funds) = swap_chain(
        &tmp.path().join("w1"),
        LightNode::with_fees(Arc::clone(&light), fees.clone()),
    );
    // The service is asked in the background from the start.
    assert!(fees.wait_idle(Duration::from_secs(10)));
    let (_svc2, floor, floor_funds) = swap_chain(&tmp.path().join("w2"), LightNode::new(light));

    // The lock's funding rate: the service's rate for the wallet's default target (6 blocks).
    assert_eq!(funds.fee_rate(), 25);
    assert_eq!(floor_funds.fee_rate(), 1);
    // A claim or refund of the swap's tree leaf: the same size, 25 times the floor's fee.
    let leaf = ltr_wallet_api::swap::quotes::LTR_CLAIM_LEAF_LEN;
    let at_floor = floor.leaf_spend_fee(leaf, 1).unwrap();
    assert!(at_floor > 1_000, "{at_floor}");
    assert_eq!(priced.leaf_spend_fee(leaf, 1).unwrap(), at_floor * 25);
}

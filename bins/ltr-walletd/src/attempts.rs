//! Wallet password guessing (docs/WALLET.md, "Password attempts"): [`PasswordGuard`], kept in
//! `ltr-wallet-api` because the method bodies there check every password through their host's
//! guard. The in-browser vault does not count with it: its unlock and password change
//! (`crates/ltr-wallet-web/src/vault.rs`) are counted by the page's worker
//! (`apps/wallet-web/src/vault/guard.ts`), a separate count kept in the browser's own storage.

pub use ltr_wallet_api::attempts::*;

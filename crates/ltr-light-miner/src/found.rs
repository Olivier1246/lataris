//! The blocks this miner found, kept in `found.json` in its data directory, each with its state
//! read from the header chain: [`FoundState::InChain`] while the chain holds it at its height,
//! [`FoundState::Lost`] while another block does, [`FoundState::Sent`] while the chain has not
//! reached that height. A reorganisation moves a block between the three.

use std::path::{Path, PathBuf};

use ltr_primitives::BlockHash;

use crate::{Found, FoundState};

/// Entries kept: the newest.
pub(crate) const KEEP: usize = 100;

/// The state of the block `ours` at a height where the header chain holds `held`.
pub(crate) fn state_of(ours: &BlockHash, held: Option<BlockHash>) -> FoundState {
    match held {
        None => FoundState::Sent,
        Some(h) if h == *ours => FoundState::InChain,
        Some(_) => FoundState::Lost,
    }
}

/// The record.
#[derive(Debug)]
pub(crate) struct FoundLog {
    path: PathBuf,
    entries: Vec<Found>,
}

impl FoundLog {
    /// The record in `path`, empty if there is none (or it cannot be read: it is only a record).
    pub(crate) fn open(path: &Path) -> Self {
        let entries = match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                tracing::warn!(path = %path.display(), error = %e, "the record of found blocks is unreadable; starting a new one");
                Vec::new()
            }),
            Err(_) => Vec::new(),
        };
        Self {
            path: path.to_owned(),
            entries,
        }
    }

    /// Every entry, oldest first.
    pub(crate) fn list(&self) -> &[Found] {
        &self.entries
    }

    /// The heights to look up.
    pub(crate) fn heights(&self) -> Vec<u32> {
        self.entries.iter().map(|f| f.height).collect()
    }

    /// Add a block just sent.
    pub(crate) fn add(&mut self, found: Found) {
        self.entries.push(found);
        let extra = self.entries.len().saturating_sub(KEEP);
        self.entries.drain(..extra);
        self.save();
    }

    /// Set each entry's state from `held`, the header chain's hash at each of [`Self::heights`]
    /// (in that order). Returns whether anything changed.
    pub(crate) fn update(&mut self, held: &[Option<BlockHash>]) -> bool {
        let mut changed = false;
        for (f, h) in self.entries.iter_mut().zip(held) {
            let Ok(ours) = f.hash.parse::<BlockHash>() else {
                continue;
            };
            let s = state_of(&ours, *h);
            if s != f.state {
                tracing::info!(height = f.height, hash = %f.hash, from = ?f.state, to = ?s, "found block");
                f.state = s;
                changed = true;
            }
        }
        if changed {
            self.save();
        }
        changed
    }

    fn save(&self) {
        let Ok(bytes) = serde_json::to_vec_pretty(&self.entries) else {
            return;
        };
        let tmp = self.path.with_extension("json.tmp");
        if let Err(e) = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, &self.path))
        {
            tracing::warn!(path = %self.path.display(), error = %e, "could not save the record of found blocks");
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn h(n: u8) -> BlockHash {
        BlockHash(ltr_crypto::sha256(&[n]))
    }

    #[test]
    fn a_found_block_goes_sent_in_chain_lost_and_back_and_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("found.json");
        let mut log = FoundLog::open(&path);
        log.add(Found {
            height: 7,
            hash: h(1).to_string(),
            state: FoundState::Sent,
            found_at: 100,
        });
        assert!(!log.update(&[None]), "the chain has not reached it");
        assert!(log.update(&[Some(h(1))]));
        assert_eq!(log.list()[0].state, FoundState::InChain);
        assert!(log.update(&[Some(h(2))]), "a reorganisation replaced it");
        assert_eq!(log.list()[0].state, FoundState::Lost);
        assert!(log.update(&[Some(h(1))]), "and went back");
        assert_eq!(log.list()[0].state, FoundState::InChain);
        let again = FoundLog::open(&path);
        assert_eq!(again.list(), log.list(), "kept across a restart");
        let mut log = again;
        for i in 0..(KEEP + 5) {
            log.add(Found {
                height: u32::try_from(i).unwrap(),
                hash: h(3).to_string(),
                state: FoundState::Sent,
                found_at: 0,
            });
        }
        assert_eq!(log.list().len(), KEEP);
        assert_eq!(
            log.list().last().unwrap().height,
            u32::try_from(KEEP + 4).unwrap()
        );
    }
}

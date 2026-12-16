//! RandomX-LTR in this process: the engine the light client checks headers with, and the keys the
//! hashing threads use.
//!
//! - **One engine per process** ([`install`]): `ltr-randomx`'s, in light mode, at most two caches
//!   and only those the header chain pins (as the Android wallet installs it), so the light
//!   client's checks are real RandomX-LTR.
//! - **One cache for both** in light mode: when the process's engine is this crate's own, the
//!   threads hash with the engine's cache of the job's key ([`Keys::Shared`]), not a second
//!   256 MiB. Otherwise (another engine installed first, or fast mode, whose dataset is its own)
//!   `ltr-miner`'s [`Preparer`] builds what the threads use ([`Keys::Own`]).
//! - **Rebuilt only at a key change**: a pause, a resume or a new thread count keeps it.

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use ltr_consensus::pow::PowHasher;
use ltr_miner::hasher::{Mode as RxMode, Prepared, Preparer};
use ltr_primitives::BlockHash;
use ltr_randomx::RandomxEngine;

use crate::Mode;

/// Caches the engine keeps at most: the current key's, and the next one's while a batch of
/// headers crosses a key change.
pub(crate) const MAX_CACHES: usize = 2;

/// The process's engine if this crate installed it (`Some`), or `None` when another RandomX-LTR
/// engine was installed first; why it could not be installed otherwise.
static ENGINE: OnceLock<Result<Option<Arc<RandomxEngine>>, String>> = OnceLock::new();

/// Install this crate's engine as the process's (once). `Ok(None)`: a RandomX-LTR engine someone
/// else installed is the process's, and is used for checks but not shared with the threads.
pub(crate) fn install() -> Result<Option<Arc<RandomxEngine>>, String> {
    ENGINE
        .get_or_init(|| {
            let engine = Arc::new(RandomxEngine::new(MAX_CACHES).holding_only_pinned());
            let dyn_engine: Arc<dyn PowHasher> = engine.clone();
            ltr_consensus::pow::set_engine(dyn_engine)
                .map_err(|other| format!("another proof-of-work engine is installed: {other}"))?;
            let ours = ltr_consensus::pow::engine()
                .is_some_and(|e| std::ptr::addr_eq(Arc::as_ptr(e), Arc::as_ptr(&engine)));
            tracing::info!(
                mode = %ltr_randomx::mode_summary(),
                shared = ours,
                "proof of work: {} in light mode, at most {MAX_CACHES} caches",
                ltr_randomx::engine::NAME
            );
            Ok(ours.then_some(engine))
        })
        .clone()
}

/// The process's engine, for the reference check of a found block.
pub(crate) fn engine() -> Option<&'static Arc<dyn PowHasher>> {
    ltr_consensus::pow::engine()
}

/// Where the threads' RandomX preparation of a key comes from.
pub(crate) enum Keys {
    /// Light mode on the engine's own cache of the key.
    Shared {
        /// The engine.
        engine: Arc<RandomxEngine>,
        /// The key in use.
        current: Mutex<Option<Arc<Prepared>>>,
    },
    /// `ltr-miner`'s preparer: its own cache (light) or dataset (fast).
    Own(Preparer),
}

impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Shared { .. } => "Keys::Shared",
            Self::Own(_) => "Keys::Own",
        })
    }
}

impl Keys {
    /// The source for `mode`: the engine's caches when it is `shared` and the mode is light.
    pub(crate) fn new(
        mode: Mode,
        shared: Option<Arc<RandomxEngine>>,
        build_threads: usize,
    ) -> Self {
        match (mode, shared) {
            (Mode::Light, Some(engine)) => Self::Shared {
                engine,
                current: Mutex::new(None),
            },
            (Mode::Light, None) => Self::Own(Preparer::new(RxMode::Light, build_threads, false)),
            (Mode::Fast, _) => Self::Own(Preparer::new(RxMode::Fast, build_threads, false)),
        }
    }

    /// Whether the threads hash with the light client's cache.
    pub(crate) fn is_shared(&self) -> bool {
        matches!(self, Self::Shared { .. })
    }

    /// Let go of the preparation held (the run has stopped): what the threads still hold goes with
    /// them.
    pub(crate) fn release(&self) {
        match self {
            Self::Own(p) => p.release(),
            Self::Shared { current, .. } => {
                let held = current
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take();
                drop(held);
            }
        }
    }

    /// The preparation for `seed`. The engine may answer "busy" (a cache for a key the header
    /// chain has not pinned was built moments ago): the caller asks again later.
    pub(crate) fn get(&self, seed: &BlockHash) -> Result<Arc<Prepared>, String> {
        match self {
            Self::Own(p) => p.get(seed),
            Self::Shared { engine, current } => {
                let mut cur = current.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(p) = cur.as_ref().filter(|p| p.seed == *seed) {
                    return Ok(Arc::clone(p));
                }
                // The old key's preparation goes before the new cache is asked for.
                *cur = None;
                let cache = engine.cache(seed).map_err(|e| e.to_string())?;
                let p = Arc::new(Prepared::light_from(*seed, cache)?);
                *cur = Some(Arc::clone(&p));
                Ok(p)
            }
        }
    }
}

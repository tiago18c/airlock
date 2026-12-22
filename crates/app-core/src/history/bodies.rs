//! The transactions read in full, `history/<signature>.json` each, so that
//! a new one writes one file and only what is looked at is read.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use solana_signature::Signature;
use wallet_core::LandedTx;
use wallet_vault::VaultError;

use crate::ranked::{Rank, Ranked};
use crate::storage::Storage;

/// The folder in the data folder that holds them.
const FOLDER: &str = "history/";

/// Shared by every copy of the history. Its lock is never held while a file
/// is read or written.
#[derive(Clone)]
pub(super) struct Bodies(Arc<Shared>);

struct Shared {
    /// `None` for a history of no store: then all of it stays in memory.
    storage: Option<Arc<dyn Storage>>,
    state: Ranked<State>,
}

#[derive(Default)]
struct State {
    /// Not in its file yet.
    unsaved: HashMap<Signature, Arc<Vec<u8>>>,
    /// No longer kept, and its file is still there.
    dropped: HashSet<Signature>,
    /// Files nothing names were looked for, once a run.
    swept: bool,
}

fn file(signature: &Signature) -> String {
    format!("{FOLDER}{signature}.json")
}

impl Bodies {
    pub fn new(storage: Option<Arc<dyn Storage>>) -> Self {
        Self(Arc::new(Shared {
            storage,
            state: Ranked::new(Rank::HistoryBodies, State::default()),
        }))
    }

    /// Keep `landed`. Answers its size in bytes.
    pub fn keep(&self, signature: &Signature, landed: &LandedTx) -> usize {
        let json = serde_json::to_vec(landed).expect("a transaction is plain data");
        let size = json.len();
        let mut state = self.0.state.lock();
        state.dropped.remove(signature);
        state.unsaved.insert(*signature, Arc::new(json));
        size
    }

    pub fn read(&self, signature: &Signature) -> Option<LandedTx> {
        let unsaved = self.0.state.lock().unsaved.get(signature).cloned();
        let json = match (unsaved, &self.0.storage) {
            (Some(json), _) => json,
            (None, Some(storage)) => Arc::new(storage.open_cache(&file(signature)).load().ok()??),
            (None, None) => return None,
        };
        serde_json::from_slice(&json).ok()
    }

    pub fn forget(&self, signature: &Signature) {
        let mut state = self.0.state.lock();
        state.unsaved.remove(signature);
        state.dropped.insert(*signature);
    }

    /// Write what has no file yet. One that fails is tried again next time.
    pub fn write(&self) -> Result<(), VaultError> {
        let Some(storage) = &self.0.storage else {
            return Ok(());
        };
        loop {
            let next = {
                let state = self.0.state.lock();
                state
                    .unsaved
                    .iter()
                    .next()
                    .map(|(signature, json)| (*signature, json.clone()))
            };
            let Some((signature, json)) = next else {
                return Ok(());
            };
            storage.open_cache(&file(&signature)).save(&json)?;
            let mut state = self.0.state.lock();
            // Unless it was read again meanwhile.
            if state
                .unsaved
                .get(&signature)
                .is_some_and(|now| Arc::ptr_eq(now, &json))
            {
                state.unsaved.remove(&signature);
            }
        }
    }

    /// Remove the files of those no longer kept and, once a run, any that
    /// `kept` does not name: a run that was cut short leaves some. What
    /// cannot be removed is found again by the next run.
    pub fn sweep(&self, kept: impl FnOnce() -> HashSet<Signature>) {
        let Some(storage) = &self.0.storage else {
            return;
        };
        let (dropped, swept) = {
            let mut state = self.0.state.lock();
            let dropped = std::mem::take(&mut state.dropped);
            (dropped, std::mem::replace(&mut state.swept, true))
        };
        for signature in &dropped {
            let _ = storage.remove(&file(signature));
        }
        if swept {
            return;
        }
        let kept = kept();
        for name in storage.list(FOLDER).unwrap_or_default() {
            let signature = name[FOLDER.len()..].split('.').next();
            let named = signature
                .and_then(|text| text.parse().ok())
                .is_some_and(|signature| kept.contains(&signature));
            if !named {
                let _ = storage.remove(&name);
            }
        }
    }
}

impl Default for Bodies {
    fn default() -> Self {
        Self::new(None)
    }
}

impl std::fmt::Debug for Bodies {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Bodies")
    }
}

/// Where the transactions are read from is no part of what a history says.
impl PartialEq for Bodies {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Bodies {}

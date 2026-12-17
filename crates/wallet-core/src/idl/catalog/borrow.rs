//! Reading transactions with another network's IDLs: the developer setting
//! "IDLs from".
//!
//! A test network can run the programs of a public one at the same addresses
//! and publish no IDL for them, so every instruction of theirs reads raw.
//! [`IdlStore::view_borrowing`] gives a view in which the network named
//! explains them instead: the IDLs that ship with the app for it, and the
//! files the person imported for it, as the catalog would show them there.
//! A program that network has nothing for keeps what the network in use has,
//! which is where an IDL read from the connected node is kept, so nothing a
//! node says is ever stored under another network.
//!
//! A program id can hold another program on another network, so a borrowed
//! IDL may say something false. Each one is marked
//! [`IdlOrigin::Borrowed`], which nothing counts as shipped or imported, and
//! a screen says so above what it explains (`review::borrowed_idls_note`).
//! Only the view is changed: the catalog, and with it Build, Programs and
//! what is stored, stay on the network in use.

use super::*;
use wallet_vault::store::MemoryStore;

/// What a [`BorrowedSet`] was worked out from: the network, how many IDLs
/// ship with the app (the pack arrives late in a browser), and the files
/// imported for that network.
pub(super) type Basis = (IdlNetwork, usize, Vec<(Pubkey, [u8; 32])>);

/// A network's IDLs as the catalog would show them there, but for what it
/// read from that network's chain.
pub(super) struct BorrowedSet {
    records: Vec<IdlRecord>,
    loaded: BTreeMap<Pubkey, Arc<[u8]>>,
}

impl<S: VaultStore, B: IdlBodies> IdlStore<S, B> {
    /// The catalog as it stands, with the IDLs of `from` in place of this
    /// network's for every program `from` has one for. Those that differ
    /// from this network's are marked [`IdlOrigin::Borrowed`]; one that is
    /// the same file here keeps its record. For reading transactions, and
    /// nothing else: see the module.
    pub fn view_borrowing(&self, from: IdlNetwork) -> CatalogView {
        if from == self.network {
            return self.view();
        }
        let set = self.borrowed_set(from);
        let here = |theirs: &IdlRecord| {
            self.records.iter().any(|ours| {
                ours.program_id == theirs.program_id
                    && ours.sha256 == theirs.sha256
                    && ours.host == theirs.host
            })
        };
        let borrowed: Vec<IdlRecord> = set
            .records
            .iter()
            .filter(|theirs| !here(theirs))
            .map(|theirs| IdlRecord {
                origin: IdlOrigin::Borrowed(from),
                // A comparison with that network's chain says nothing here.
                check: None,
                ..theirs.clone()
            })
            .collect();
        let replaced = |program_id: &Pubkey| {
            borrowed
                .iter()
                .any(|record| record.program_id == *program_id)
        };
        // A program read from a file that was replaced goes with that file.
        let mut records: Vec<IdlRecord> = self
            .records
            .iter()
            .filter(|ours| !replaced(&ours.program_id) && !ours.host.is_some_and(|h| replaced(&h)))
            .cloned()
            .collect();
        let mut loaded = self.loaded.clone();
        for record in &borrowed {
            let file = record.host.unwrap_or(record.program_id);
            if let Some(body) = set.loaded.get(&file) {
                if record.host.is_none() || replaced(&file) {
                    loaded.insert(file, body.clone());
                }
            }
        }
        records.extend(borrowed);
        records.sort_by_key(|record| record.program_id);
        CatalogView {
            records,
            loaded,
            clients: self.clients.clone(),
        }
    }

    /// The IDLs of `from`, worked out once and kept until what they were
    /// worked out from changes.
    fn borrowed_set(&self, from: IdlNetwork) -> Arc<BorrowedSet> {
        let files: Vec<&IndexedRecord> = self
            .elsewhere
            .iter()
            .filter(|entry| entry.network == Some(from) && entry.record.origin == IdlOrigin::File)
            .collect();
        let basis: Basis = (
            from,
            self.embedded.len(),
            files
                .iter()
                .map(|entry| (entry.record.program_id, entry.record.sha256))
                .collect(),
        );
        let mut kept = self
            .borrowed
            .lock()
            .unwrap_or_else(|held| held.into_inner());
        if let Some((_, set)) = kept.as_ref().filter(|(known, _)| *known == basis) {
            return set.clone();
        }
        // A catalog of its own, in memory, so the rules that pick a file
        // for a program are the catalog's and nothing stored is touched.
        let mut there = IdlStore::open_on(MemoryStore::new(), MemoryBodies::new(), from);
        there.add_embedded(self.embedded.clone());
        for entry in files {
            let program_id = entry.record.program_id;
            if let Ok(Some(body)) = self.bodies.load(from, &program_id) {
                // One that no longer reads is left out, as it would be there.
                let _ = there.import(&body, Some(program_id));
            }
        }
        let set = Arc::new(BorrowedSet {
            records: std::mem::take(&mut there.records),
            loaded: std::mem::take(&mut there.loaded),
        });
        *kept = Some((basis, set.clone()));
        set
    }
}

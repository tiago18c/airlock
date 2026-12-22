//! Transaction history: what the wallets did on chain, as nodes listed it,
//! and what this app sent. Everything in it can be read from a node again, so
//! it is a cache, saved deferred. `history.json` is the index: what a list
//! shows, and how far each wallet was listed. A transaction read in full is
//! kept in a file of its own ([`bodies`]), so it is read once.

use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use solana_pubkey::Pubkey;
use solana_signature::Signature;
use wallet_core::{AddressSignature, Cluster, LandedTx};
use wallet_vault::store::{check_saveable, load_json, LoadProblem, VaultStore};
use wallet_vault::VaultError;

use crate::notices::TxStatus;
use crate::storage::{Storage, HISTORY_FILE};
use bodies::Bodies;
pub use listing::Place;
use listing::{Gap, Listing};

mod bodies;
mod listing;

/// How much history is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Keep {
    /// Transactions, across every cluster. Past it the oldest go, never one
    /// still waiting for its outcome.
    entries: usize,
    /// Bytes of the transactions read in full, when room is short. Past it
    /// only the entry is kept, and opening one reads it from the node again.
    bodies: Option<usize>,
}

/// On a disk: as many as versions before the index kept, so none is lost to
/// it. That is an index of some 1.5 MB, the most that a new transaction
/// writes, and about 25 MB of transactions.
#[cfg(not(target_arch = "wasm32"))]
const KEEP: Keep = Keep {
    entries: 5_000,
    bodies: None,
};
/// A browser gives a page about 5 MB for everything, the vault included, and
/// refuses every save past it. History takes under half.
#[cfg(target_arch = "wasm32")]
const KEEP: Keep = Keep {
    entries: 2_000,
    bodies: Some(1_500_000),
};

impl Default for Keep {
    fn default() -> Self {
        KEEP
    }
}

/// How often a node may say it does not have a transaction before it is no
/// longer asked.
pub const MAX_MISSES: u8 = 3;

/// One transaction a wallet took part in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    #[serde(with = "text")]
    pub signature: Signature,
    pub cluster: Cluster,
    /// The wallet addresses it names, as far as known.
    #[serde(default, with = "texts")]
    pub addresses: Vec<Pubkey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<u64>,
    /// When its block was made, in unix seconds, if the node said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_time: Option<i64>,
    /// When this app first saw it, in unix seconds.
    pub seen: i64,
    pub outcome: Outcome,
    /// What the screen that sent it called it, when it was sent from here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Its bytes as sent from here, until the node's copy is read.
    #[serde(
        default,
        with = "maybe_base64",
        skip_serializing_if = "Option::is_none"
    )]
    pub sent_wire: Option<Vec<u8>>,
    /// The node's copy, with what running it did: [`History::landed`] reads it.
    #[serde(default, skip_serializing_if = "Details::is_unread")]
    pub details: Details,
    /// How often a node said it does not have it.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub misses: u8,
}

fn is_zero(misses: &u8) -> bool {
    *misses == 0
}

/// Whether the node's copy of a transaction is kept.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Details {
    /// It was not read yet.
    #[default]
    Unread,
    /// Its size in bytes.
    Kept(usize),
    /// It was read, and there was no room for it.
    Dropped,
}

impl Details {
    fn is_unread(&self) -> bool {
        *self == Self::Unread
    }
}

/// What came of a transaction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    /// Sent from here, and not landed yet.
    Pending,
    Succeeded,
    /// It landed and failed: its fee was paid, and nothing else it did stayed.
    Failed {
        error: String,
    },
}

impl HistoryEntry {
    /// Whether it is worth asking a node for it in full, to keep.
    pub fn wants_details(&self) -> bool {
        self.details == Details::Unread
            && self.outcome != Outcome::Pending
            && self.misses < MAX_MISSES
    }

    /// Whether this app sent it: the screen that did named it.
    fn sent_here(&self) -> bool {
        self.label.is_some()
    }

    /// Newest first: one still waiting on top, then by slot, then by when
    /// this app saw it.
    fn order_key(&self) -> (bool, u64, i64) {
        (self.slot.is_none(), self.slot.unwrap_or(0), self.seen)
    }
}

/// Newest first. A copy shares its entries, and what was read in full.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct History {
    entries: Vec<Arc<HistoryEntry>>,
    listings: Vec<Listing>,
    bodies: Bodies,
    keep: Keep,
}

impl History {
    pub fn entries(&self) -> &[Arc<HistoryEntry>] {
        &self.entries
    }

    pub fn get(&self, signature: &Signature) -> Option<&HistoryEntry> {
        self.entries
            .iter()
            .find(|entry| entry.signature == *signature)
            .map(|entry| &**entry)
    }

    /// The node's copy of `entry`, read from its file. `None` when it is not
    /// kept, or its file is missing or damaged ([`lost`](Self::lost)).
    pub fn landed(&self, entry: &HistoryEntry) -> Option<LandedTx> {
        if !matches!(entry.details, Details::Kept(_)) {
            return None;
        }
        // The same signature landed in another slot is of another network.
        self.bodies
            .read(&entry.signature)
            .filter(|landed| Some(landed.slot) == entry.slot)
    }

    /// The bytes of `entry`: the node's, or what was sent from here.
    pub fn wire(&self, entry: &HistoryEntry) -> Option<Vec<u8>> {
        self.landed(entry)
            .map(|landed| landed.wire)
            .or_else(|| entry.sent_wire.clone())
    }

    /// The transactions of `cluster`, newest first.
    pub fn on<'a>(
        &'a self,
        cluster: &'a Cluster,
    ) -> impl Iterator<Item = &'a Arc<HistoryEntry>> + 'a {
        self.entries
            .iter()
            .filter(move |entry| entry.cluster == *cluster)
    }

    /// A transaction this app sent. It shows at once, read from `wire`, and
    /// is waiting for its outcome.
    pub fn record_sent(
        &mut self,
        signature: Signature,
        cluster: &Cluster,
        wire: &[u8],
        addresses: Vec<Pubkey>,
        label: &str,
        now: i64,
    ) {
        if let Some(entry) = self.find_mut(&signature, cluster) {
            entry.sent_wire.get_or_insert_with(|| wire.to_vec());
            entry.label.get_or_insert_with(|| label.to_string());
            add_addresses(&mut entry.addresses, &addresses);
            return;
        }
        self.entries.push(Arc::new(HistoryEntry {
            signature,
            cluster: cluster.clone(),
            addresses,
            slot: None,
            block_time: None,
            seen: now,
            outcome: Outcome::Pending,
            label: Some(label.to_string()),
            sent_wire: Some(wire.to_vec()),
            details: Details::Unread,
            misses: 0,
        }));
        self.settle();
    }

    /// What the tracker found of a transaction sent from here. One that did
    /// not land goes: history is what happened on chain. Returns whether
    /// anything changed.
    pub fn set_status(&mut self, signature: &Signature, status: &TxStatus) -> bool {
        let Some(at) = self
            .entries
            .iter()
            .position(|entry| entry.signature == *signature)
        else {
            return false;
        };
        let entry = Arc::make_mut(&mut self.entries[at]);
        match status {
            TxStatus::Sent => return false,
            TxStatus::Confirmed { slot } => {
                entry.outcome = Outcome::Succeeded;
                entry.slot.get_or_insert(*slot);
            }
            TxStatus::Failed { error } => {
                entry.outcome = Outcome::Failed {
                    error: error.clone(),
                };
            }
            TxStatus::Rejected { .. }
            | TxStatus::Expired
            | TxStatus::Unknown
            | TxStatus::NotSent => {
                // A listing found it, so it landed whatever the tracker says.
                if entry.outcome != Outcome::Pending || entry.details != Details::Unread {
                    return false;
                }
                self.entries.remove(at);
                return true;
            }
        }
        self.settle();
        true
    }

    /// What a node listed for `address` on `cluster`, newest first. Returns
    /// whether anything changed.
    pub fn merge_listed(
        &mut self,
        cluster: &Cluster,
        address: Pubkey,
        listed: &[AddressSignature],
        now: i64,
    ) -> bool {
        let known: HashMap<Signature, usize> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.cluster == *cluster)
            .map(|(at, entry)| (entry.signature, at))
            .collect();
        let mut changed = false;
        for item in listed {
            let outcome = match &item.err {
                Some(error) => Outcome::Failed {
                    error: error.clone(),
                },
                None => Outcome::Succeeded,
            };
            if let Some(at) = known.get(&item.signature) {
                let was = &mut self.entries[*at];
                let mut entry = HistoryEntry::clone(was);
                add_addresses(&mut entry.addresses, &[address]);
                entry.slot = Some(item.slot);
                entry.block_time = item.block_time.or(entry.block_time);
                entry.outcome = outcome;
                if entry != **was {
                    *was = Arc::new(entry);
                    changed = true;
                }
                continue;
            }
            changed = true;
            self.entries.push(Arc::new(HistoryEntry {
                signature: item.signature,
                cluster: cluster.clone(),
                addresses: vec![address],
                slot: Some(item.slot),
                block_time: item.block_time,
                seen: now,
                outcome,
                label: None,
                sent_wire: None,
                details: Details::Unread,
                misses: 0,
            }));
        }
        if changed {
            self.settle();
        }
        changed
    }

    /// One page a node listed for `address` on `cluster`, asked for `limit`:
    /// the newest, or those before `before`. A page that does not reach what
    /// was listed already leaves a gap, and a short one is all the node has.
    /// Returns whether anything changed.
    pub fn merge_page(
        &mut self,
        cluster: &Cluster,
        address: Pubkey,
        before: Option<Place>,
        listed: &[AddressSignature],
        limit: usize,
        now: i64,
    ) -> bool {
        let page: Vec<Place> = listed
            .iter()
            .map(|item| Place {
                signature: item.signature,
                slot: item.slot,
            })
            .collect();
        let known = self
            .listings
            .iter()
            .position(|listing| listing.is_of(cluster, &address));
        let at = known.unwrap_or_else(|| {
            self.listings.push(Listing {
                cluster: cluster.clone(),
                address,
                newest: None,
                gaps: Vec::new(),
            });
            self.listings.len() - 1
        });
        let was = self.listings[at].clone();
        self.listings[at].take(before, &page, listed.len() < limit);
        let moved = known.is_none() || self.listings[at] != was;
        // After the listing: what is dropped for room cuts it again.
        self.merge_listed(cluster, address, listed, now) || moved
    }

    fn listing(&self, cluster: &Cluster, address: &Pubkey) -> Option<&Listing> {
        self.listings
            .iter()
            .find(|listing| listing.is_of(cluster, address))
    }

    /// Where to go on listing `address` on `cluster` to fill its newest gap.
    /// `None` without one, or when the node had no more of it.
    pub fn fill_from(&self, cluster: &Cluster, address: &Pubkey) -> Option<Place> {
        self.listing(cluster, address)?
            .gaps
            .iter()
            .find(|gap| gap.to.is_some() && !gap.spent)
            .map(|gap| gap.from)
    }

    /// Where to go on listing what is older than all that is kept of
    /// `address` on `cluster`. `None` when the node had nothing older, there
    /// is no room for it, or the address was not listed yet.
    pub fn older_from(&self, cluster: &Cluster, address: &Pubkey) -> Option<Place> {
        let last = self.listing(cluster, address)?.gaps.last()?;
        (!last.spent && !self.is_full()).then_some(last.from)
    }

    /// Whether the node listed nothing older than what is kept of `address`
    /// on `cluster`.
    pub fn reached_start(&self, cluster: &Cluster, address: &Pubkey) -> bool {
        self.listing(cluster, address)
            .is_some_and(|listing| listing.gaps.last().is_none_or(|last| last.spent))
    }

    /// The transactions of `addresses` on `cluster` with others after them,
    /// going back, that may be missing.
    pub fn gaps(&self, cluster: &Cluster, addresses: &[Pubkey]) -> Vec<Signature> {
        addresses
            .iter()
            .filter_map(|address| self.listing(cluster, address))
            .flat_map(|listing| &listing.gaps)
            .filter(|gap| gap.to.is_some())
            .map(|gap| gap.from.signature)
            .collect()
    }

    /// Ask again for what the node of `cluster` had no more of: another node
    /// may. That is its gaps, and what is older than all that is kept.
    /// Returns whether there is any.
    pub fn retry_gaps(&mut self, cluster: &Cluster) -> bool {
        let mut any = false;
        for listing in &mut self.listings {
            for gap in &mut listing.gaps {
                if listing.cluster == *cluster && gap.spent {
                    gap.spent = false;
                    any = true;
                }
            }
        }
        any
    }

    /// Whether as many are kept as there may be, so that an older one listed
    /// now would go at once.
    pub fn is_full(&self) -> bool {
        self.entries.len() >= self.keep.entries
    }

    /// Up to `limit` transactions of `cluster` that have not been read in
    /// full, newest first.
    pub fn wanting_details(&self, cluster: &Cluster, limit: usize) -> Vec<Signature> {
        self.on(cluster)
            // Past the first one there was no room for, none is kept.
            .take_while(|entry| entry.sent_here() || entry.details != Details::Dropped)
            .filter(|entry| entry.wants_details())
            .take(limit)
            .map(|entry| entry.signature)
            .collect()
    }

    /// What a node said of a transaction in full: what it holds, or `None`
    /// when it does not have it. Returns whether anything changed.
    pub fn set_landed(
        &mut self,
        signature: &Signature,
        cluster: &Cluster,
        landed: Option<LandedTx>,
    ) -> bool {
        let bodies = self.bodies.clone();
        let Some(entry) = self.find_mut(signature, cluster) else {
            return false;
        };
        let Some(landed) = landed else {
            entry.misses = entry.misses.saturating_add(1);
            return true;
        };
        entry.slot = Some(landed.slot);
        entry.block_time = landed.block_time.or(entry.block_time);
        entry.outcome = match &landed.err {
            Some(error) => Outcome::Failed {
                error: error.clone(),
            },
            None => Outcome::Succeeded,
        };
        entry.sent_wire = None;
        entry.details = Details::Kept(bodies.keep(signature, &landed));
        self.settle();
        true
    }

    /// The file of a transaction read in full is missing or damaged: it is
    /// read from a node again. Returns whether anything changed.
    pub fn lost(&mut self, signature: &Signature, cluster: &Cluster) -> bool {
        match self.find_mut(signature, cluster) {
            Some(entry) if matches!(entry.details, Details::Kept(_)) => {
                entry.details = Details::Unread;
                true
            }
            _ => false,
        }
    }

    fn find_mut(&mut self, signature: &Signature, cluster: &Cluster) -> Option<&mut HistoryEntry> {
        self.entries
            .iter_mut()
            .find(|entry| entry.signature == *signature && entry.cluster == *cluster)
            .map(Arc::make_mut)
    }

    /// Newest first, and no more than there is room for.
    fn settle(&mut self) {
        self.entries
            .sort_by_key(|entry| std::cmp::Reverse(entry.order_key()));
        while self.entries.len() > self.keep.entries {
            let Some(oldest) = self
                .entries
                .iter()
                .rposition(|entry| entry.outcome != Outcome::Pending)
            else {
                break;
            };
            let gone = self.entries.remove(oldest);
            self.bodies.forget(&gone.signature);
            self.cut_listings(&gone);
        }
        self.drop_bodies();
    }

    /// `gone` was dropped for room: its wallets are listed only down to what
    /// is left of them.
    fn cut_listings(&mut self, gone: &HistoryEntry) {
        let Some(slot) = gone.slot else {
            return;
        };
        let entries = &self.entries;
        self.listings.retain_mut(|listing| {
            if listing.cluster != gone.cluster || !gone.addresses.contains(&listing.address) {
                return true;
            }
            let oldest = entries
                .iter()
                .rev()
                .filter(|entry| entry.cluster == listing.cluster)
                .filter(|entry| entry.addresses.contains(&listing.address))
                .find_map(|entry| {
                    Some(Place {
                        signature: entry.signature,
                        slot: entry.slot?,
                    })
                });
            match oldest {
                Some(oldest) if listing.newest.is_some_and(|new| new.slot >= oldest.slot) => {
                    listing.cut(slot, oldest);
                    true
                }
                _ => false,
            }
        });
    }

    /// Where room is short, keep only so much of what was read in full: what
    /// this app sent first, where wallets look for what set an account up,
    /// then the newest.
    fn drop_bodies(&mut self) {
        let Some(room) = self.keep.bodies else {
            return;
        };
        let (sent, listed): (Vec<_>, Vec<_>) =
            self.entries.iter_mut().partition(|entry| entry.sent_here());
        let mut used = 0;
        for entry in sent.into_iter().chain(listed) {
            let Details::Kept(size) = entry.details else {
                continue;
            };
            used += size;
            if used > room {
                Arc::make_mut(entry).details = Details::Dropped;
                self.bodies.forget(&entry.signature);
            }
        }
    }

    /// Take what versions before the index kept in the same file, `old`: each
    /// transaction beside its entry, and which wallets' first was listed.
    /// They did not notice a listing that left a gap, so any may be between
    /// the newest and the oldest kept.
    fn carry_over(&mut self, old: OldHistory) {
        for (entry, old) in self.entries.iter_mut().zip(old.entries) {
            if let Some(landed) = old.landed {
                let entry = Arc::make_mut(entry);
                entry.details = Details::Kept(self.bodies.keep(&entry.signature, &landed));
            }
        }
        for entry in &self.entries {
            let Some(slot) = entry.slot else {
                continue;
            };
            let place = Place {
                signature: entry.signature,
                slot,
            };
            let gap = |from, to| Gap {
                from,
                to,
                spent: false,
            };
            for address in &entry.addresses {
                let known = self
                    .listings
                    .iter_mut()
                    .find(|listing| listing.is_of(&entry.cluster, address));
                match known {
                    Some(listing) => {
                        let newest = listing.newest.unwrap_or(place);
                        listing.gaps = vec![gap(newest, Some(place)), gap(place, None)];
                    }
                    None => self.listings.push(Listing {
                        cluster: entry.cluster.clone(),
                        address: *address,
                        newest: Some(place),
                        gaps: vec![gap(place, None)],
                    }),
                }
            }
        }
        for listing in &mut self.listings {
            let started = old
                .starts
                .iter()
                .any(|start| listing.is_of(&start.cluster, &start.address));
            if let Some(oldest) = listing.gaps.last_mut() {
                oldest.spent = started;
            }
        }
        self.settle();
    }
}

fn add_addresses(known: &mut Vec<Pubkey>, more: &[Pubkey]) {
    for address in more {
        if !known.contains(address) {
            known.push(*address);
        }
    }
}

/// The index as `history.json` holds it.
#[derive(Default, Deserialize)]
struct Stored {
    entries: Vec<HistoryEntry>,
    /// Versions before the index wrote none, and drop it when they save.
    #[serde(default)]
    listings: Option<Vec<Listing>>,
}

/// What versions before the index kept in the same file beside that.
#[derive(Deserialize)]
struct OldHistory {
    entries: Vec<OldEntry>,
    #[serde(default)]
    starts: Vec<OldStart>,
}

#[derive(Deserialize)]
struct OldEntry {
    #[serde(default)]
    landed: Option<LandedTx>,
}

/// A wallet whose first transaction on a cluster was listed.
#[derive(Deserialize)]
struct OldStart {
    cluster: Cluster,
    #[serde(with = "text")]
    address: Pubkey,
}

/// The history and its files: the index, and one for each transaction read
/// in full.
pub struct HistoryStore {
    store: Box<dyn VaultStore>,
    data: History,
    problem: Option<LoadProblem>,
    carried_over: bool,
}

impl HistoryStore {
    pub fn open(storage: Arc<dyn Storage>) -> Self {
        Self::open_keeping(storage, KEEP)
    }

    fn open_keeping(storage: Arc<dyn Storage>, keep: Keep) -> Self {
        let store = storage.open(HISTORY_FILE);
        let (stored, problem): (Stored, _) = load_json(&*store, "history");
        let carried_over = stored.listings.is_none() && !stored.entries.is_empty();
        let mut data = History {
            entries: stored.entries.into_iter().map(Arc::new).collect(),
            listings: stored.listings.unwrap_or_default(),
            bodies: Bodies::new(Some(storage)),
            keep,
        };
        if carried_over {
            let old = store.load().ok().flatten();
            let old = old.and_then(|json| serde_json::from_slice(&json).ok());
            data.carry_over(old.unwrap_or(OldHistory {
                entries: Vec::new(),
                starts: Vec::new(),
            }));
        }
        Self {
            store,
            data,
            problem,
            carried_over,
        }
    }

    pub fn load_problem(&self) -> Option<&LoadProblem> {
        self.problem.as_ref()
    }

    /// Whether the file was of a version before the index, so all of it is
    /// to be saved in the files of this one.
    pub fn carried_over(&self) -> bool {
        self.carried_over
    }

    pub fn data(&self) -> &History {
        &self.data
    }

    pub fn data_mut(&mut self) -> &mut History {
        &mut self.data
    }

    /// Writes the transactions read in full since the last save. It needs
    /// the store no more, and may take seconds for a history carried over.
    pub fn write_bodies(&self) -> impl FnOnce() -> Result<(), VaultError> + 'static {
        let saveable = check_saveable(&self.problem);
        let bodies = (!self.short_of_room()).then(|| self.data.bodies.clone());
        move || {
            saveable?;
            bodies.map_or(Ok(()), |bodies| bodies.write())
        }
    }

    fn short_of_room(&self) -> bool {
        self.data.keep.bodies.is_some()
    }

    /// The transactions go first, so that the index never names one that was
    /// not written. Where room is short it is the index: the one it replaces
    /// may hold them all, and one that is missing is read again.
    pub fn save(&self) -> Result<(), VaultError> {
        #[derive(Serialize)]
        struct Index<'a> {
            entries: Vec<&'a HistoryEntry>,
            listings: &'a [Listing],
        }

        check_saveable(&self.problem)?;
        let index = Index {
            entries: self.data.entries.iter().map(|entry| &**entry).collect(),
            listings: &self.data.listings,
        };
        let json = serde_json::to_vec(&index).map_err(|e| VaultError::Serde(e.to_string()))?;
        if !self.short_of_room() {
            self.data.bodies.write()?;
        }
        self.store.save(&json)?;
        self.data.bodies.sweep(|| {
            let entries = self.data.entries.iter();
            entries.map(|entry| entry.signature).collect()
        });
        self.data.bodies.write()
    }
}

/// A value as its text, such as a signature in base58.
mod text {
    use serde::{Deserialize, Deserializer, Serializer};
    use std::fmt::Display;
    use std::str::FromStr;

    pub fn serialize<T: Display, S: Serializer>(
        value: &T,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_str(value)
    }

    pub fn deserialize<'de, T, D>(deserializer: D) -> Result<T, D::Error>
    where
        T: FromStr,
        T::Err: Display,
        D: Deserializer<'de>,
    {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// Addresses, each as its text.
mod texts {
    use serde::{Deserialize, Deserializer, Serializer};
    use solana_pubkey::Pubkey;

    pub fn serialize<S: Serializer>(keys: &[Pubkey], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(keys.iter().map(Pubkey::to_string))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<Pubkey>, D::Error> {
        Vec::<String>::deserialize(deserializer)?
            .iter()
            .map(|text| text.parse().map_err(serde::de::Error::custom))
            .collect()
    }
}

/// Bytes, if any, as base64.
mod maybe_base64 {
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(
        bytes: &Option<Vec<u8>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match bytes {
            Some(bytes) => serializer.serialize_some(&STANDARD.encode(bytes)),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Vec<u8>>, D::Error> {
        Option::<String>::deserialize(deserializer)?
            .map(|text| STANDARD.decode(text).map_err(serde::de::Error::custom))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::MemoryStorage;

    fn sig(byte: u8) -> Signature {
        Signature::from([byte; 64])
    }

    fn key(byte: u8) -> Pubkey {
        Pubkey::new_from_array([byte; 32])
    }

    fn listed(byte: u8, slot: u64, err: Option<&str>) -> AddressSignature {
        AddressSignature {
            signature: sig(byte),
            slot,
            block_time: Some(1_700_000_000 + slot as i64),
            err: err.map(str::to_string),
        }
    }

    fn landed(slot: u64, err: Option<&str>) -> LandedTx {
        LandedTx {
            slot,
            block_time: Some(1_700_000_000),
            wire: vec![9; 4],
            err: err.map(str::to_string),
            fee: 5_000,
            loaded_writable: Vec::new(),
            loaded_readonly: Vec::new(),
            pre_balances: vec![10, 0],
            post_balances: vec![4, 1],
            token_balances: Vec::new(),
            logs: vec!["Program log: hi".into()],
        }
    }

    #[test]
    fn listings_merge_by_signature_newest_first_across_addresses() {
        let mut history = History::default();
        let devnet = Cluster::Devnet;
        assert!(history.merge_listed(
            &devnet,
            key(1),
            &[
                listed(2, 20, None),
                listed(1, 10, Some("custom program error: 0x1"))
            ],
            100,
        ));
        assert!(history.merge_listed(
            &devnet,
            key(2),
            &[listed(3, 30, None), listed(2, 20, None)],
            101
        ));
        // The same listing again changes nothing.
        assert!(!history.merge_listed(
            &devnet,
            key(2),
            &[listed(3, 30, None), listed(2, 20, None)],
            102
        ));

        let order: Vec<_> = history.on(&devnet).map(|entry| entry.signature).collect();
        assert_eq!(order, vec![sig(3), sig(2), sig(1)]);
        assert_eq!(
            history.get(&sig(2)).unwrap().addresses,
            vec![key(1), key(2)]
        );
        assert_eq!(
            history.get(&sig(1)).unwrap().outcome,
            Outcome::Failed {
                error: "custom program error: 0x1".into()
            }
        );
        assert_eq!(history.on(&Cluster::MainnetBeta).count(), 0);
    }

    #[test]
    fn a_sent_transaction_waits_on_top_then_lands_or_goes() {
        let mut history = History::default();
        let devnet = Cluster::Devnet;
        history.merge_listed(&devnet, key(1), &[listed(1, 10, None)], 100);
        history.record_sent(sig(7), &devnet, &[1, 2, 3], vec![key(1)], "Sign", 200);
        history.record_sent(sig(8), &devnet, &[4, 5, 6], vec![key(1)], "Sign", 201);

        let order: Vec<_> = history.on(&devnet).map(|entry| entry.signature).collect();
        assert_eq!(order, vec![sig(8), sig(7), sig(1)]);
        let sent = history.get(&sig(7)).unwrap();
        assert_eq!(sent.outcome, Outcome::Pending);
        assert_eq!(history.wire(sent), Some(vec![1, 2, 3]));
        // Not asked in full while it is waiting.
        assert_eq!(history.wanting_details(&devnet, 10), vec![sig(1)]);

        assert!(history.set_status(&sig(7), &TxStatus::Confirmed { slot: 50 }));
        assert_eq!(history.get(&sig(7)).unwrap().outcome, Outcome::Succeeded);
        assert_eq!(history.get(&sig(7)).unwrap().slot, Some(50));
        assert!(history.set_status(&sig(8), &TxStatus::Expired));
        assert!(history.get(&sig(8)).is_none());
        // A final status after it landed changes nothing.
        assert!(!history.set_status(&sig(7), &TxStatus::Unknown));
        assert_eq!(history.wanting_details(&devnet, 10), vec![sig(7), sig(1)]);
    }

    #[test]
    fn a_transaction_read_in_full_is_not_asked_again_and_a_missing_one_only_so_often() {
        let mut history = History::default();
        let devnet = Cluster::Devnet;
        history.merge_listed(
            &devnet,
            key(1),
            &[listed(2, 20, None), listed(1, 10, None)],
            100,
        );

        assert!(history.set_landed(&sig(2), &devnet, Some(landed(20, Some("failed")))));
        let entry = history.get(&sig(2)).unwrap();
        assert_eq!(history.landed(entry).unwrap().fee, 5_000);
        assert_eq!(
            entry.outcome,
            Outcome::Failed {
                error: "failed".into()
            }
        );
        assert_eq!(history.wanting_details(&devnet, 10), vec![sig(1)]);

        for _ in 0..MAX_MISSES {
            assert_eq!(history.wanting_details(&devnet, 10), vec![sig(1)]);
            history.set_landed(&sig(1), &devnet, None);
        }
        assert!(history.wanting_details(&devnet, 10).is_empty());
    }

    #[test]
    fn it_keeps_the_newest_and_never_drops_one_waiting() {
        let mut history = History::default();
        let devnet = Cluster::Devnet;
        history.record_sent(sig(0), &devnet, &[1], vec![key(1)], "Sign", 0);
        let listed: Vec<_> = (1..=KEEP.entries as u64 + 5)
            .rev()
            .map(|slot| AddressSignature {
                signature: Signature::from({
                    let mut bytes = [0u8; 64];
                    bytes[..8].copy_from_slice(&slot.to_le_bytes());
                    bytes[63] = 1;
                    bytes
                }),
                slot,
                block_time: None,
                err: None,
            })
            .collect();
        history.merge_listed(&devnet, key(1), &listed, 1);
        assert_eq!(history.entries().len(), KEEP.entries);
        assert_eq!(history.entries()[0].signature, sig(0));
        assert_eq!(history.entries()[1].slot, Some(KEEP.entries as u64 + 5));
    }

    /// The listing of wallet 1, newest first, one transaction a slot.
    fn page(slots: std::ops::RangeInclusive<u8>) -> Vec<AddressSignature> {
        slots.rev().map(|n| listed(n, u64::from(n), None)).collect()
    }

    fn place(slot: u8) -> Place {
        Place {
            signature: sig(slot),
            slot: u64::from(slot),
        }
    }

    /// Merge a page of wallet 1, asked for 3 at a time.
    fn take(history: &mut History, before: Option<Place>, page: &[AddressSignature]) -> bool {
        history.merge_page(&Cluster::Devnet, key(1), before, page, 3, 1)
    }

    fn gaps(history: &History) -> Vec<Signature> {
        history.gaps(&Cluster::Devnet, &[key(1)])
    }

    #[test]
    fn older_pages_go_on_from_the_oldest_listed_until_the_first() {
        let devnet = Cluster::Devnet;
        let mut history = History::default();
        assert!(!history.reached_start(&devnet, &key(1)), "not listed yet");
        // The newest page is full: there may be more.
        take(&mut history, None, &page(3..=5));
        history.record_sent(sig(9), &devnet, &[1], vec![key(1)], "Sign", 2);
        assert_eq!(history.older_from(&devnet, &key(1)), Some(place(3)));
        assert!(!history.reached_start(&devnet, &key(1)));
        // The next page is short: that was the first.
        assert!(take(&mut history, Some(place(3)), &page(2..=2)));
        assert_eq!(history.older_from(&devnet, &key(1)), None);
        assert!(history.reached_start(&devnet, &key(1)));
        assert!(!history.reached_start(&Cluster::MainnetBeta, &key(1)));
        assert!(!take(&mut history, None, &page(3..=5)), "nothing new");
        assert!(history.reached_start(&devnet, &key(1)));
        assert!(gaps(&history).is_empty());
    }

    #[test]
    fn a_page_that_does_not_reach_what_is_kept_leaves_a_gap() {
        let devnet = Cluster::Devnet;
        let mut history = History::default();
        take(&mut history, None, &page(1..=2));
        assert!(history.reached_start(&devnet, &key(1)));
        // Seven new ones, of which the page has three.
        take(&mut history, None, &page(7..=9));
        assert_eq!(gaps(&history), [sig(7)]);
        assert_eq!(history.fill_from(&devnet, &key(1)), Some(place(7)));
        // Seven more leave a second gap above it.
        take(&mut history, None, &page(14..=16));
        assert_eq!(gaps(&history), [sig(14), sig(7)]);
        take(&mut history, Some(place(14)), &page(11..=13));
        assert_eq!(gaps(&history), [sig(11), sig(7)], "not there yet");
        // Past the end of the one, and into the other.
        take(&mut history, Some(place(11)), &page(5..=10));
        assert_eq!(gaps(&history), [sig(5)]);
        take(&mut history, Some(place(5)), &page(2..=4));
        assert!(gaps(&history).is_empty());
        assert_eq!(history.on(&devnet).count(), 16);
        assert!(history.reached_start(&devnet, &key(1)));
    }

    #[test]
    fn a_transaction_sent_from_here_does_not_hide_a_gap() {
        let devnet = Cluster::Devnet;
        let mut history = History::default();
        take(&mut history, None, &page(1..=2));
        history.record_sent(sig(9), &devnet, &[1], vec![key(1)], "Sign", 2);
        history.set_status(&sig(9), &TxStatus::Confirmed { slot: 9 });
        take(&mut history, None, &page(7..=9));
        assert_eq!(gaps(&history), [sig(7)]);
    }

    #[test]
    fn a_node_that_forgot_leaves_the_gap_until_it_is_tried_again() {
        let devnet = Cluster::Devnet;
        let mut history = History::default();
        take(&mut history, None, &page(1..=3));
        take(&mut history, None, &page(8..=9));
        assert_eq!(gaps(&history), [sig(8)]);
        assert_eq!(history.fill_from(&devnet, &key(1)), None);
        assert!(!history.retry_gaps(&Cluster::Testnet));
        assert!(history.retry_gaps(&devnet));
        assert_eq!(history.fill_from(&devnet, &key(1)), Some(place(8)));
        // Nothing at all, as when it does not know the one asked before.
        take(&mut history, Some(place(8)), &[]);
        assert_eq!(gaps(&history), [sig(8)]);
        assert_eq!(history.fill_from(&devnet, &key(1)), None);
    }

    #[test]
    fn another_node_can_be_asked_for_older_ones() {
        let devnet = Cluster::Devnet;
        let mut history = History::default();
        take(&mut history, None, &page(8..=9));
        assert_eq!(history.older_from(&devnet, &key(1)), None);
        assert!(history.retry_gaps(&devnet));
        assert_eq!(history.older_from(&devnet, &key(1)), Some(place(8)));
        assert!(!history.reached_start(&devnet, &key(1)));
    }

    #[test]
    fn a_node_that_is_behind_changes_nothing() {
        let mut history = History::default();
        take(&mut history, None, &page(1..=2));
        take(&mut history, None, &page(2..=4));
        assert!(!take(&mut history, None, &page(1..=3)));
        assert!(!take(&mut history, None, &page(1..=2)));
        assert!(gaps(&history).is_empty());
        assert!(history.reached_start(&Cluster::Devnet, &key(1)));
    }

    #[test]
    fn what_is_dropped_for_room_is_not_called_complete() {
        let devnet = Cluster::Devnet;
        let mut history = History {
            keep: Keep {
                entries: 4,
                bodies: None,
            },
            ..History::default()
        };
        take(&mut history, None, &page(1..=2));
        take(&mut history, None, &page(5..=7));
        assert_eq!(history.entries().len(), 4);
        assert_eq!(gaps(&history), [sig(5)], "2 is still kept below it");
        assert!(!history.reached_start(&devnet, &key(1)));
        take(&mut history, None, &page(6..=8));
        // 2 went, so what is missing is only what is older than 5.
        assert!(gaps(&history).is_empty());
        assert!(!history.reached_start(&devnet, &key(1)));
        assert!(history.is_full());
        assert_eq!(history.older_from(&devnet, &key(1)), None, "no room");
    }

    /// What a version before the index wrote.
    const OLD: &str = r#"{"entries":[
        {"signature":"SIG3","cluster":{"kind":"devnet"},"addresses":["KEY1"],"slot":30,"blockTime":5,"seen":9,"outcome":"succeeded","label":null,"sentWire":null,"landed":LANDED,"misses":0},
        {"signature":"SIG2","cluster":{"kind":"devnet"},"addresses":["KEY1"],"slot":20,"blockTime":null,"seen":9,"outcome":{"failed":{"error":"boom"}},"label":"Sign","sentWire":"AQI=","landed":null,"misses":2},
        {"signature":"SIG1","cluster":{"kind":"devnet"},"addresses":["KEY1","KEY2"],"slot":10,"blockTime":null,"seen":9,"outcome":"succeeded","label":null,"sentWire":null,"landed":null,"misses":0}],
        "starts":[{"cluster":{"kind":"devnet"},"address":"KEY1"}]}"#;

    fn old_file() -> String {
        let landed = serde_json::to_string(&landed(30, None)).unwrap();
        [1, 2, 3]
            .iter()
            .fold(OLD.replace("LANDED", &landed), |json, n| {
                json.replace(&format!("SIG{n}"), &sig(*n).to_string())
                    .replace(&format!("KEY{n}"), &key(*n).to_string())
            })
    }

    #[test]
    fn a_file_from_before_the_index_is_carried_over_whole() {
        let storage = MemoryStorage::default();
        storage.put(HISTORY_FILE, old_file().as_bytes());
        let store = HistoryStore::open(Arc::new(storage.clone()));
        assert!(store.load_problem().is_none() && store.carried_over());
        store.save().unwrap();
        let index = String::from_utf8(storage.read(HISTORY_FILE).unwrap()).unwrap();
        assert!(!index.contains("Program log"), "{index}");

        let store = HistoryStore::open(Arc::new(storage.clone()));
        assert!(!store.carried_over());
        let mut history = store.data().clone();
        let devnet = Cluster::Devnet;
        let entry = |n: u8| history.get(&sig(n)).unwrap();
        assert_eq!(history.landed(entry(3)), Some(landed(30, None)));
        assert_eq!(history.wire(entry(2)), Some(vec![1, 2]));
        assert_eq!(entry(2).label.as_deref(), Some("Sign"));
        assert_eq!(entry(2).misses, 2);
        assert_eq!(entry(1).addresses, [key(1), key(2)]);
        // It may have had a gap it did not know of: the node is asked, once.
        assert!(history.reached_start(&devnet, &key(1)));
        assert_eq!(gaps(&history), [sig(3)]);
        // Newer ones that do not reach it make that gap longer, not another.
        let mut longer = history.clone();
        take(&mut longer, None, &page(37..=39));
        assert_eq!(gaps(&longer), [sig(37)]);
        let all = [
            listed(3, 30, None),
            listed(2, 20, Some("boom")),
            listed(1, 10, None),
        ];
        take(&mut history, None, &all);
        assert!(gaps(&history).is_empty());
    }

    /// The shape versions before the index read.
    #[test]
    fn a_version_before_the_index_reads_what_this_one_writes() {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Entry {
            #[serde(with = "text")]
            signature: Signature,
            #[serde(default)]
            slot: Option<u64>,
            seen: i64,
            outcome: Outcome,
            #[serde(default, with = "maybe_base64")]
            sent_wire: Option<Vec<u8>>,
            #[serde(default)]
            landed: Option<LandedTx>,
        }
        #[derive(Deserialize)]
        struct Old {
            entries: Vec<Entry>,
        }
        let storage = MemoryStorage::default();
        storage.put(HISTORY_FILE, old_file().as_bytes());
        let store = HistoryStore::open(Arc::new(storage.clone()));
        store.save().unwrap();
        let old: Old = serde_json::from_slice(&storage.read(HISTORY_FILE).unwrap()).unwrap();
        assert_eq!(old.entries.len(), 3);
        let first = &old.entries[0];
        assert_eq!(
            (first.signature, first.slot, first.seen),
            (sig(3), Some(30), 9)
        );
        // It reads the transaction from a node again.
        assert!(first.landed.is_none());
        assert_eq!(old.entries[1].sent_wire, Some(vec![1, 2]));
        assert!(matches!(old.entries[1].outcome, Outcome::Failed { .. }));
    }

    #[test]
    fn a_new_transaction_writes_its_own_file_and_the_index() {
        let storage = MemoryStorage::default();
        let mut store = HistoryStore::open(Arc::new(storage.clone()));
        let file = |n: u8| format!("history/{}.json", sig(n));
        let history = store.data_mut();
        take(history, None, &page(1..=2));
        history.set_landed(&sig(1), &Cluster::Devnet, Some(landed(1, None)));
        store.save().unwrap();
        // A file nothing names, as a run that was cut short leaves.
        storage.put(&file(9), b"{}");
        let mut store = HistoryStore::open(Arc::new(storage.clone()));
        let history = store.data_mut();
        history.set_landed(&sig(2), &Cluster::Devnet, Some(landed(2, None)));
        assert_eq!(
            history.landed(history.get(&sig(2)).unwrap()),
            Some(landed(2, None))
        );
        store.save().unwrap();
        assert_eq!((storage.writes(&file(1)), storage.writes(&file(2))), (1, 1));
        assert_eq!(storage.read(&file(9)), None);
        let again = HistoryStore::open(Arc::new(storage.clone()));
        assert_eq!(again.data(), store.data());

        // One that cannot be read is read from the node again.
        storage.put(&file(2), b"{ not json");
        let mut history = again.data().clone();
        assert_eq!(history.landed(history.get(&sig(2)).unwrap()), None);
        assert!(history.wanting_details(&Cluster::Devnet, 9).is_empty());
        assert!(history.lost(&sig(2), &Cluster::Devnet));
        assert_eq!(history.wanting_details(&Cluster::Devnet, 9), [sig(2)]);
        assert!(!history.lost(&sig(2), &Cluster::Devnet));
    }

    #[test]
    fn a_failed_write_keeps_the_transaction_and_the_old_index() {
        let storage = MemoryStorage::default();
        storage.put(HISTORY_FILE, old_file().as_bytes());
        let store = HistoryStore::open(Arc::new(storage.clone()));
        storage.refuse_saves(true);
        assert!(store.write_bodies()().is_err());
        assert!(store.save().is_err());
        assert_eq!(storage.read(HISTORY_FILE).unwrap(), old_file().as_bytes());
        let history = store.data();
        assert!(history.landed(history.get(&sig(3)).unwrap()).is_some());
        storage.refuse_saves(false);
        store.save().unwrap();
        assert!(HistoryStore::open(Arc::new(storage)).data() == store.data());
    }

    #[test]
    fn a_file_that_cannot_be_read_starts_empty_and_a_copy_is_kept() {
        let storage = MemoryStorage::default();
        storage.put(HISTORY_FILE, b"{ not json");
        let store = HistoryStore::open(Arc::new(storage.clone()));
        assert!(store.load_problem().is_some());
        assert!(store.data().entries().is_empty());
        store.save().unwrap();
        assert!(storage.read("history.json.unreadable").is_some());

        storage.refuse_reads(true);
        let store = HistoryStore::open(Arc::new(storage));
        assert!(store.data().entries().is_empty());
        assert!(store.write_bodies()().is_err() && store.save().is_err());
    }

    #[test]
    fn where_room_is_short_the_index_goes_first_and_old_transactions_are_dropped() {
        /// A browser's store: it refuses what does not fit in `room`.
        struct Tight(MemoryStorage, usize);
        struct TightFile(MemoryStorage, usize, String);
        impl Storage for Tight {
            fn open(&self, name: &str) -> Box<dyn VaultStore> {
                Box::new(TightFile(self.0.clone(), self.1, name.into()))
            }
            fn list(&self, prefix: &str) -> Result<Vec<String>, VaultError> {
                self.0.list(prefix)
            }
            fn remove(&self, name: &str) -> Result<(), VaultError> {
                self.0.remove(name)
            }
        }
        impl VaultStore for TightFile {
            fn load(&self) -> Result<Option<Vec<u8>>, VaultError> {
                Ok(self.0.read(&self.2))
            }
            fn save(&self, bytes: &[u8]) -> Result<(), VaultError> {
                let names = self.0.list("").unwrap().into_iter();
                let names = names.chain(self.0.list("history/").unwrap());
                let used: usize = names
                    .filter(|name| *name != self.2)
                    .map(|name| self.0.read(&name).unwrap().len())
                    .sum();
                if used + bytes.len() > self.1 {
                    return Err(VaultError::Io("quota".into()));
                }
                self.0.put(&self.2, bytes);
                Ok(())
            }
        }

        // Ten transactions in one file, sent from here the oldest of them.
        let body = serde_json::to_string(&landed(1, None)).unwrap();
        let entries: Vec<String> = (1..=10u8)
            .rev()
            .map(|n| {
                format!(
                    r#"{{"signature":"{}","cluster":{{"kind":"devnet"}},"addresses":["{}"],"slot":{n},"seen":1,"outcome":"succeeded","label":{},"landed":{}}}"#,
                    sig(n),
                    key(1),
                    if n == 1 { r#""Sign""# } else { "null" },
                    body.replace(r#""slot":1"#, &format!(r#""slot":{n}"#)),
                )
            })
            .collect();
        let old = format!(r#"{{"entries":[{}]}}"#, entries.join(","));
        let memory = MemoryStorage::default();
        memory.put(HISTORY_FILE, old.as_bytes());
        // Room for the old file and little more.
        let storage = Arc::new(Tight(memory.clone(), old.len() + 100));
        let keep = Keep {
            entries: 10,
            bodies: Some(body.len() * 4 + 10),
        };
        let store = HistoryStore::open_keeping(storage, keep);
        store.write_bodies()().unwrap();
        store.save().unwrap();

        let mut history = store.data().clone();
        let kept: Vec<_> = (1..=10u8)
            .filter(|n| history.landed(history.get(&sig(*n)).unwrap()).is_some())
            .collect();
        assert_eq!(
            kept,
            [1, 8, 9, 10],
            "the one sent from here, and the newest"
        );
        assert_eq!(memory.list("history/").unwrap().len(), 4);
        // What there is no room for is not read again and again.
        assert!(history.wanting_details(&Cluster::Devnet, 10).is_empty());
        take(&mut history, None, &page(9..=11));
        assert_eq!(history.wanting_details(&Cluster::Devnet, 10), [sig(11)]);
    }
}

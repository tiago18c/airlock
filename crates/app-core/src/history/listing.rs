//! How far a node's listing of an address reaches, and where it has gaps.
//! Entries alone cannot say: two neighbours may have others between them.

use serde::{Deserialize, Serialize};
use solana_pubkey::Pubkey;
use solana_signature::Signature;
use wallet_core::Cluster;

/// A transaction's place in what a node lists of an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    #[serde(with = "super::text")]
    pub signature: Signature,
    pub slot: u64,
}

/// A stretch not listed yet, from just before `from`, going back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Gap {
    pub from: Place,
    /// The next one listed. `None` when nothing older is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Place>,
    /// The node had no more of it: it is all there is, or all the node kept.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub spent: bool,
}

/// What a node has listed of `address`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Listing {
    pub cluster: Cluster,
    #[serde(with = "super::text")]
    pub address: Pubkey,
    /// `None` when the node listed nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newest: Option<Place>,
    /// Newest first. The last is what came before the oldest listed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gaps: Vec<Gap>,
}

impl Listing {
    pub fn is_of(&self, cluster: &Cluster, address: &Pubkey) -> bool {
        self.address == *address && self.cluster == *cluster
    }

    /// Take one page a node listed, newest first: its newest, or those
    /// before `before`. `short` when it had no more to give.
    pub fn take(&mut self, before: Option<Place>, page: &[Place], short: bool) {
        // One the page reached, or went past.
        let passed = |place: &Place| {
            page.last().is_some_and(|last| place.slot > last.slot)
                || page.iter().any(|one| one.signature == place.signature)
                || before.is_some_and(|before| before.signature == place.signature)
        };
        if let (None, [first, .., last] | [first @ last]) = (before, page) {
            match self.newest {
                // A node behind the last one asked: it says nothing new.
                Some(newest) if first.slot < newest.slot => return,
                Some(newest) if !passed(&newest) => {
                    // One gap with the one that starts there, as in a file
                    // from before gaps were kept.
                    let joined = self
                        .gaps
                        .first()
                        .filter(|gap| gap.from == newest)
                        .and_then(|gap| gap.to);
                    if joined.is_some() {
                        self.gaps.remove(0);
                    }
                    self.gaps.insert(
                        0,
                        Gap {
                            from: *last,
                            to: joined.or(Some(newest)),
                            spent: short,
                        },
                    );
                }
                Some(_) => {}
                None => {
                    self.gaps = vec![Gap {
                        from: *last,
                        to: None,
                        spent: short,
                    }]
                }
            }
            self.newest = Some(*first);
        }
        self.gaps.retain_mut(|gap| {
            if before.is_some_and(|before| gap.from.slot > before.slot) {
                return true;
            }
            if !passed(&gap.from) {
                gap.spent |= short;
                return true;
            }
            if gap.to.is_some_and(|to| passed(&to)) {
                return false;
            }
            gap.from = page.last().copied().unwrap_or(gap.from);
            gap.spent = short;
            true
        });
    }

    /// The one at `slot` is no longer kept, nor any older. `oldest` is what
    /// is left: what came before it can be listed again.
    pub fn cut(&mut self, slot: u64, oldest: Place) {
        self.gaps.retain(|gap| gap.from.slot > slot);
        match self.gaps.last_mut() {
            Some(gap) if gap.to.is_none_or(|to| to.slot <= slot) => {
                gap.to = None;
                gap.spent = false;
            }
            _ => self.gaps.push(Gap {
                from: oldest,
                to: None,
                spent: false,
            }),
        }
    }
}

//! Whether an account's XMSS wallet comes in fresh, signing from its first
//! leaf, or restored, signing only a move to its next key
//! ([`KeyPhrase::restored`](crate::wallets::record::KeyPhrase)).
//!
//! Two copies of one XMSS key that both sign from their first leaf sign
//! some leaf twice, which gives the key away. So a fresh XMSS wallet lives
//! on one device only, and every other copy of its words comes in restored.
//!
//! Where the chain can be read it is read first, and a key it shows in use
//! makes the wallet restored, with nothing asked: its key no longer the
//! first (it was rotated), fewer than every leaf left (a signature landed),
//! `Migrate` having moved it, or the account there at all when this device
//! did not set it up. Setting up an account takes no signature of its key,
//! so a device that set one up need never have signed: it may hold a fresh
//! copy all the same, about to sign from leaf 0.
//!
//! What the chain cannot see: a copy that holds the words and has not
//! signed or set anything up, a signature that never landed, one on another
//! cluster, and an account closed and created again. So when it shows none
//! of the above, words typed in, or an XMSS wallet added at that number on
//! this device before ([`SeedRecord::xmss_comes_restored`]), are asked
//! about: whether another device or copy holds the wallet, or ever signed
//! with it.
//!
//! [`SeedRecord::xmss_comes_restored`]: crate::wallets::seeds::SeedRecord::xmss_comes_restored

use super::leaves::LeafMarks;
use crate::ids::SeedId;
use crate::wallets::roster::RosterError;
use crate::wallets::seeds::SeedKind;
use crate::wallets::vault::VaultData;
use crate::wallets::vector::{address, SchemeId, WalletAccount, PROGRAM_ID};
use solana_pubkey::Pubkey;
use wallet_vault::store::VaultStore;

/// What the chain says of the XMSS account made from a number's first key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum XmssChain {
    /// Not read: no node on this device, or the node did not answer.
    Unread,
    /// Nothing at the address.
    Absent,
    /// An account part way created at the address: someone is setting it
    /// up. No leaf of it can have landed yet.
    Unfinished,
    /// Something at the address that no `Initialize` makes into the
    /// account, or an account whose key cannot be read: the key signs for
    /// nothing there.
    Unusable,
    /// The account, complete. `first` when it holds the first key still,
    /// and `next_leaf` is the lowest leaf the chain accepts from the key it
    /// holds.
    Holds { first: bool, next_leaf: u32 },
    /// `Migrate` moved the account to a key the wallet does not hold.
    Moved,
}

impl XmssChain {
    /// What `read` (the head of the account at `first_key`'s address, read
    /// as the Wallets list reads it) says. `None` when it was not read.
    pub fn of(read: Option<&WalletAccount>, first_key: &[u8]) -> Self {
        match read {
            None => Self::Unread,
            Some(WalletAccount::Absent) => Self::Absent,
            Some(WalletAccount::Unfinished { .. }) => Self::Unfinished,
            Some(WalletAccount::Unusable(_)) => Self::Unusable,
            Some(WalletAccount::Moved { .. }) => Self::Moved,
            Some(WalletAccount::Ready(account)) => match account.current_key() {
                // A key of the wrong length: no key of the phrase is it.
                None => Self::Unusable,
                Some(key) => Self::Holds {
                    first: key == first_key,
                    next_leaf: account.next_leaf().unwrap_or(0),
                },
            },
        }
    }

    /// Whether an account is at the address, made or being made.
    fn exists(&self) -> bool {
        matches!(self, Self::Unfinished | Self::Holds { .. })
    }
}

/// What the chain showed of a key in use, which makes a wallet restored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XmssUse {
    /// The account holds a later key: it was rotated.
    Rotated,
    /// The first key signed: `next_leaf` is the lowest leaf left.
    Signed { next_leaf: u32 },
    /// `Migrate` moved the account.
    Moved,
    /// The account is there, or being made, and this device did not set it
    /// up: another device has its key, and may hold a fresh copy.
    SetUpElsewhere,
}

/// What the chain showed when the person is asked, for the words of the
/// question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XmssSeen {
    /// Not read: no node on this device, or the node did not answer.
    Unread,
    /// No account at the address.
    NoAccount,
    /// Something at the address the key signs for nothing in.
    Unusable,
    /// The account this device set up, with no leaf of its first key used.
    SetUpHere,
}

/// How an XMSS wallet of an account comes in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XmssArrival {
    /// From its first leaf: no other copy of the words may have signed, or
    /// this device's own marks cover every leaf the chain shows used.
    Fresh,
    /// Restored, with no question: the chain shows the key in use.
    Restored(XmssUse),
    /// Ask the person whether another device or copy holds the wallet, or
    /// ever signed with it, saying what the chain showed. Nothing it showed
    /// proves no copy does.
    Ask(XmssSeen),
}

impl XmssArrival {
    /// Whether the chain was read before the person is asked.
    pub fn checked(&self) -> bool {
        !matches!(self, Self::Ask(XmssSeen::Unread))
    }
}

/// The facts of a number that decide how its XMSS wallet comes in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct XmssFacts {
    /// The account's words were made on this device.
    pub made_here: bool,
    /// An XMSS wallet was added at this number on this device before.
    pub opened_before: bool,
    /// This device's mark of the first key: the lowest leaf it has not
    /// signed with, when it signed or took a state. Marks outlive a removed
    /// wallet.
    pub own_mark: Option<u32>,
    /// A transaction sent from this device that set the account up landed
    /// (its history). History outlives a removed wallet too.
    pub set_up_here: bool,
}

/// How an XMSS wallet of an account comes in, from what this device knows
/// and what the chain says.
///
/// - The chain first, when it was read. A move, a later key, or a leaf of
///   the first key used that this device's own mark does not cover makes it
///   restored. So does an account there that this device did not set up.
/// - Then words made here, added for the first time: fresh. No other copy
///   has had them from this device.
/// - Words made here and added before, whose marks are still here: fresh.
///   The marks keep this device from signing with a leaf it used.
/// - Anything else: ask.
pub fn decide_xmss_arrival(facts: XmssFacts, chain: &XmssChain) -> XmssArrival {
    let XmssFacts {
        made_here,
        opened_before,
        own_mark,
        set_up_here,
    } = facts;
    match *chain {
        XmssChain::Moved => return XmssArrival::Restored(XmssUse::Moved),
        XmssChain::Holds { first: false, .. } => return XmssArrival::Restored(XmssUse::Rotated),
        XmssChain::Holds {
            first: true,
            next_leaf,
        } if next_leaf > 0 && !own_mark.is_some_and(|mark| mark >= next_leaf) => {
            return XmssArrival::Restored(XmssUse::Signed { next_leaf });
        }
        _ if chain.exists() && !set_up_here => {
            return XmssArrival::Restored(XmssUse::SetUpElsewhere);
        }
        _ => {}
    }
    if made_here && (!opened_before || own_mark.is_some()) {
        return XmssArrival::Fresh;
    }
    XmssArrival::Ask(match chain {
        XmssChain::Unread => XmssSeen::Unread,
        XmssChain::Unusable => XmssSeen::Unusable,
        XmssChain::Absent => XmssSeen::NoAccount,
        // Here only when this device set it up.
        XmssChain::Unfinished | XmssChain::Holds { .. } | XmssChain::Moved => XmssSeen::SetUpHere,
    })
}

/// [`decide_xmss_arrival`] for the XMSS wallet of number `sub` of the
/// account `seed`, whose first key is `first_key`, from the vault and the
/// marks of this device.
/// `set_up_here` when this device's history has the account set up from
/// here ([`xmss_account`] is its address).
pub fn xmss_arrival<M: VaultStore>(
    data: &VaultData,
    marks: &LeafMarks<M>,
    seed: SeedId,
    sub: u32,
    first_key: &[u8],
    chain: &XmssChain,
    set_up_here: bool,
) -> Result<XmssArrival, RosterError> {
    let record = data
        .seeds
        .iter()
        .find(|record| record.id == seed)
        .ok_or(RosterError::NoSuchSeed)?;
    let kind = SeedKind::Vector {
        scheme: SchemeId::Xmss,
    };
    let opened_before = record
        .sub(sub)
        .is_some_and(|open| open.opened.contains(&kind));
    let account = xmss_account(first_key)?;
    let facts = XmssFacts {
        made_here: record.made_here,
        opened_before,
        own_mark: marks.next_leaf(&account, first_key),
        set_up_here,
    };
    Ok(decide_xmss_arrival(facts, chain))
}

/// The Vector account of an XMSS wallet whose first key is `first_key`.
pub fn xmss_account(first_key: &[u8]) -> Result<Pubkey, RosterError> {
    address(&PROGRAM_ID, SchemeId::Xmss, first_key)
        .map_err(|err| RosterError::Derive(err.to_string()))
}

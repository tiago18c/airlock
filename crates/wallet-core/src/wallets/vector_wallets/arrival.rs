//! Whether an account's XMSS wallet comes in fresh, signing from its first
//! leaf, or restored, signing only a move to its next key
//! ([`KeyPhrase::restored`](crate::wallets::record::KeyPhrase)).
//!
//! The rule alone ([`SeedRecord::xmss_comes_restored`]) says restored
//! whenever another copy of the words may exist: words typed in, or an
//! XMSS wallet added at that number on this device before. Where the rule
//! says so, the chain is read first. When it shows the key in use, the
//! wallet comes in restored and nothing is asked. When it shows none, the
//! person is asked, since the chain cannot prove that no copy signed.
//!
//! What the chain counts as use, of the account at the first key's address:
//! its key no longer the first (it was rotated), fewer than every leaf left
//! (a signature landed), or `Migrate` having moved it. What it cannot see: a
//! signature that never landed, one on another cluster, and an account
//! closed and created again, which starts over at the first key with every
//! leaf. So an absent or untouched account proves nothing: the person is
//! asked.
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
    /// No account its key signs for: nothing at the address, one part way
    /// created, or something no `Initialize` makes into the account. No
    /// leaf of it ever landed on this cluster.
    NoAccount,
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
            Some(WalletAccount::Absent | WalletAccount::Unfinished { .. }) => Self::NoAccount,
            Some(WalletAccount::Unusable(_)) => Self::NoAccount,
            Some(WalletAccount::Moved { .. }) => Self::Moved,
            Some(WalletAccount::Ready(account)) => Self::Holds {
                first: account.current_key().is_none_or(|key| key == first_key),
                next_leaf: account.next_leaf().unwrap_or(0),
            },
        }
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
}

/// How an XMSS wallet of an account comes in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XmssArrival {
    /// From its first leaf: no other copy of the words may have signed, or
    /// this device's own marks cover every leaf the chain shows used.
    Fresh,
    /// Restored, with no question: the chain shows the key in use.
    Restored(XmssUse),
    /// Ask the person whether a copy of the words ever signed with the key.
    /// `checked` when the chain was read and showed no use, which still
    /// proves nothing; `false` when it could not be read.
    Ask { checked: bool },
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
}

/// How an XMSS wallet of an account comes in, from what this device knows
/// and what the chain says.
///
/// - Words made here, added for the first time: fresh, without reading the
///   chain. No other copy has had them from this device.
/// - Otherwise the chain decides first. A move, a later key, or a leaf of
///   the first key used that this device's own mark does not cover makes it
///   restored.
/// - Words made here and added before, whose marks are still here: fresh.
///   The marks keep this device from signing with a leaf it used.
/// - Anything else: ask.
pub fn decide_xmss_arrival(facts: XmssFacts, chain: &XmssChain) -> XmssArrival {
    let XmssFacts {
        made_here,
        opened_before,
        own_mark,
    } = facts;
    if made_here && !opened_before {
        return XmssArrival::Fresh;
    }
    match *chain {
        XmssChain::Moved => return XmssArrival::Restored(XmssUse::Moved),
        XmssChain::Holds { first: false, .. } => return XmssArrival::Restored(XmssUse::Rotated),
        XmssChain::Holds {
            first: true,
            next_leaf,
        } if next_leaf > 0 && !own_mark.is_some_and(|mark| mark >= next_leaf) => {
            return XmssArrival::Restored(XmssUse::Signed { next_leaf });
        }
        XmssChain::Holds { .. } | XmssChain::NoAccount | XmssChain::Unread => {}
    }
    if made_here && own_mark.is_some() {
        return XmssArrival::Fresh;
    }
    XmssArrival::Ask {
        checked: *chain != XmssChain::Unread,
    }
}

/// [`decide_xmss_arrival`] for the XMSS wallet of number `sub` of the
/// account `seed`, whose first key is `first_key`, from the vault and the
/// marks of this device.
pub fn xmss_arrival<M: VaultStore>(
    data: &VaultData,
    marks: &LeafMarks<M>,
    seed: SeedId,
    sub: u32,
    first_key: &[u8],
    chain: &XmssChain,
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
    };
    Ok(decide_xmss_arrival(facts, chain))
}

/// The Vector account of an XMSS wallet whose first key is `first_key`.
pub fn xmss_account(first_key: &[u8]) -> Result<Pubkey, RosterError> {
    address(&PROGRAM_ID, SchemeId::Xmss, first_key)
        .map_err(|err| RosterError::Derive(err.to_string()))
}

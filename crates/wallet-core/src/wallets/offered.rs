//! Which wallets are offered (D26). Two lists offer wallets: the picker of
//! the wallet the app acts as, and a site's connect request. Each wallet
//! says whether it is listed there, and is offered unless the person turned
//! that off in its settings. Every other list has every wallet: the Wallets
//! screen, Send's From, the fee payer pickers, the forms of Add wallet,
//! exports and shares.
//!
//! The rule is written once, in [`offer`], which both lists call. What a
//! list keeps although it is not offered is the caller's to say: the picker
//! keeps the wallet the app is acting as, so it always shows its value, and
//! a connect request keeps what the site was already given, which turning
//! the tick off does not take back.

use crate::ids::WalletId;
use crate::wallets::record::{WalletKind, WalletRecord};
use crate::wallets::roster::{ShareableAccount, WalletSummary};
use crate::wallets::vault::VaultData;

/// A wallet, as one of the lists that offer wallets has it.
pub trait Offered {
    /// The wallet's own setting: listed where wallets are offered.
    fn is_offered(&self) -> bool;
}

impl Offered for WalletRecord {
    fn is_offered(&self) -> bool {
        self.offered && !self.kind.wrong_key() && self.kind.squad_absence().is_none()
    }
}

impl Offered for WalletSummary {
    fn is_offered(&self) -> bool {
        let absent = self.contract.as_ref().and_then(WalletKind::squad_absence);
        self.offered && !self.wrong_key && absent.is_none()
    }
}

impl Offered for ShareableAccount {
    fn is_offered(&self) -> bool {
        self.offered
    }
}

/// What a list that offers wallets shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer<T> {
    /// The wallets listed, in the order given: each one that is offered,
    /// and each one the list keeps although it is not.
    pub listed: Vec<T>,
    /// There are wallets, and not one of them is offered. The list says so,
    /// and where that is changed, rather than stand empty or hold only what
    /// it keeps.
    pub none_offered: bool,
}

/// The wallets of `all` a list offers: those offered, and those `kept`
/// keeps, in the order of `all`.
pub fn offer<T: Offered + Clone>(all: &[T], kept: impl Fn(&T) -> bool) -> Offer<T> {
    Offer {
        listed: all
            .iter()
            .filter(|wallet| wallet.is_offered() || kept(wallet))
            .cloned()
            .collect(),
        none_offered: !all.is_empty() && !all.iter().any(Offered::is_offered),
    }
}

/// The wallet to take when nothing chose one, such as the first wallet the
/// app acts as: the first one offered, or the first of all when none is.
pub fn first_offered<T: Offered>(all: &[T]) -> Option<&T> {
    all.iter()
        .find(|wallet| wallet.is_offered())
        .or_else(|| all.first())
}

impl VaultData {
    /// Say whether wallet `id` is offered. Nothing else changes: not the
    /// wallet the app acts as, nor what a site was given. Answers whether
    /// the wallet is here.
    pub fn set_offered(&mut self, id: WalletId, offered: bool) -> bool {
        match self.wallets.iter_mut().find(|wallet| wallet.id == id) {
            Some(wallet) => {
                wallet.offered = offered;
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
#[path = "offered_tests.rs"]
mod tests;

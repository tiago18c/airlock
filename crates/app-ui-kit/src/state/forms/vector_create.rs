//! The creation of a Vector account that takes more than one transaction,
//! run one transaction at a time from the Sign screen.

use dioxus::prelude::*;
use wallet_core::WalletId;

/// A creation under way: whose account, which of its transactions is on
/// the Sign screen, of how many, and the log flow of that transaction, so
/// Submit can offer the next one once it lands. Nothing of it is kept past
/// the session: the chain says how far an account is, and Initialize goes
/// on from there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VectorCreateRun {
    pub wallet: WalletId,
    pub step: usize,
    pub of: usize,
    pub flow: Option<u64>,
}

#[derive(Clone, Copy)]
pub struct VectorCreateForm {
    pub run: Signal<Option<VectorCreateRun>>,
}

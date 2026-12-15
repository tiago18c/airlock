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
    /// The wallet's label, as Review and Sign names it.
    pub label: String,
    /// Which of the run's transactions is on screen, and how many it sends:
    /// those that landed and those left as planned now.
    pub step: usize,
    pub of: usize,
    /// The run began with the account part way created, or the chain went
    /// past what it sent: it finishes the account, and the transactions it
    /// did not send are not counted.
    pub finishes: bool,
    pub flow: Option<u64>,
    /// The account's length the transaction on screen was built from, so
    /// the next is planned only once the node has it past that.
    pub from_len: Option<usize>,
    /// The account's length once it lands: past that, a transaction the
    /// run did not send landed too.
    pub to_len: usize,
}

#[derive(Clone, Copy)]
pub struct VectorCreateForm {
    pub run: Signal<Option<VectorCreateRun>>,
}

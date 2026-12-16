//! Wallets that are not a key on this device: offline wallets, programmatic
//! signers and Squads multisigs. Also the switcher that picks which wallet
//! the app acts as.

use super::CHANGE_WALLET;
use crate::actions::wallets::member_candidates;
use crate::state::forms::SendOpen;
use crate::state::session::{Session, WalletSummary};
use crate::ui::{
    Address, AddressHeader, AddressRow, AddressSelect, CopyButton, Modal, SelectedChip,
    WalletPicker,
};
use dioxus::prelude::*;
use solana_pubkey::Pubkey;
use std::str::FromStr;
use wallet_core::programmatic::programmatic_signer_address;
use wallet_core::squads::{Squad, SquadNetwork, SquadsProgram};
use wallet_core::{
    Authority, Category, KeypairSigner, NewSigner, Origin, SquadAbsence, WalletClass, WalletId,
    WalletKind, WalletRecord, WalletSigner,
};

mod account_source;
mod change_form;
mod checklist;
mod contract_row;
mod fee_refill;
mod hardware_form;
mod key_share;
mod offer_setting;
mod offline_form;
mod programmatic_form;
mod settings;
mod squads_form;
mod switcher;
mod typed_signer;
mod vector_form;
mod vector_migrate;
mod vector_row;

use account_source::*;
use change_form::ChangeSection;
pub(in crate::ui) use checklist::*;
pub use contract_row::*;
use fee_refill::*;
pub use hardware_form::*;
pub use key_share::*;
pub(in crate::ui) use offer_setting::*;
pub use offline_form::*;
pub use programmatic_form::*;
pub(in crate::ui) use settings::*;
pub use squads_form::*;
pub use switcher::*;
pub(in crate::ui) use typed_signer::*;
pub use vector_form::*;
use vector_migrate::VectorMigrateSection;
pub use vector_row::use_vector_reads;
use vector_row::VectorFacts;
pub(in crate::ui) use vector_row::{rent_note, still_to_come, VectorReads};

pub fn find_id(wallets: &[WalletSummary], value: &str) -> Option<WalletId> {
    wallets
        .iter()
        .find(|wallet| wallet.id.to_string() == value)
        .map(|wallet| wallet.id)
}

/// Wallets that can pay fees for another on `cluster`. In the offline app,
/// which never submits, an offline wallet can too: its key is on the online
/// device, which signs as the fee payer and submits.
///
/// A key's own wallet (SIMD-0759) pays with a v2 transaction, so it is
/// offered only where the network takes one
/// ([`wallet_core::Cluster::takes_typed_signers`]): anywhere else what it paid for would
/// be refused by the node.
pub(in crate::ui) fn payers(
    wallets: &[WalletSummary],
    offline_app: bool,
    cluster: &wallet_core::Cluster,
) -> Vec<WalletSummary> {
    wallets
        .iter()
        .filter(|wallet| match wallet.class {
            WalletClass::Hot => !wallet.wrong_key,
            WalletClass::Offline => offline_app,
            _ => false,
        })
        .filter(|wallet| wallet.typed_signer.is_none() || cluster.takes_typed_signers())
        .cloned()
        .collect()
}

/// Wallets that are an Ed25519 key, which can be the authority of a
/// programmatic signer or a Vector wallet: the hot ones, and the offline
/// ones. A typed signer is a key of another scheme, which signs only for
/// its own address: it pays fees ([`payers`]) and is no authority.
fn keys(wallets: &[WalletSummary]) -> Vec<WalletSummary> {
    wallets
        .iter()
        .filter(|wallet| matches!(wallet.class, WalletClass::Hot | WalletClass::Offline))
        .filter(|wallet| !wallet.wrong_key)
        .filter(|wallet| wallet.typed_signer.is_none())
        .cloned()
        .collect()
}

/// Marks the wallet the app is acting as.
#[component]
pub(in crate::ui) fn CurrentChip() -> Element {
    rsx! {
        SelectedChip { text: "current", title: "The wallet the app is acting as" }
    }
}

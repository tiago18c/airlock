//! The Wallets screen as one list: accounts, each with its wallets by
//! sub-account, beside multisigs and standalone wallets, in the order they
//! were added.
//!
//! An account is one recovery phrase. Its keys and wallets at number 0 sit
//! right under its row, then each sub-account (numbers 1 and up) nested once
//! more. A number has one row per key, Ed25519 then each post-quantum key
//! added, with that key's wallets inside it and the one that stands for the
//! key on its header (D27); a + adds the keys and wallets not added yet. An
//! ML-DSA-44 key is its wallet, at the address it signs for itself: it has
//! no line of its own, and is named by that address wherever it is named.
//! Every entry carries a chip that
//! says what holds it, which the header's filter narrows the list by.
//!
//! A wallet one key controls is listed under that key: a programmatic signer
//! or a Vector wallet whose authority is a standalone key here sits under
//! that key's row, and one whose authority is a wallet of an account sits
//! under that wallet's number, after the wallets at paths of their own.
//!
//! What the list is made of is worked out here from the summaries and the
//! accounts the session gives; nothing here derives a key or an address.

use crate::state::session::{Session, WalletSummary};
use crate::ui::wallets::kinds::ContractWalletRow;
use crate::ui::wallets::WalletRow;
use crate::ui::{ActionSheet, CopyButton, Glyph, Icon, Modal, PaneMenu};
use dioxus::prelude::*;
use std::collections::HashMap;
use wallet_core::vector::{scheme_offered, signs_here, SchemeId};
use wallet_core::{
    key_kinds, key_order, Protocol, SeedId, SeedKind, SeedRecord, SubAccount, WalletClass,
    WalletId, WalletKind, SEED_SCHEMES, TYPED_SIGNER_PROPOSAL, TYPED_SIGNER_SCHEMES,
};
use wallet_flows::seeds::{KindStatus, VectorState};

mod account;
mod dialogs;
mod init_ask;
pub(in crate::ui) mod key_row;
mod number;
mod other_paths;
mod sub_dialogs;
mod typed_ask;
mod xmss_ask;

pub(in crate::ui) use other_paths::OtherPaths;

pub(in crate::ui) use account::AccountEntry;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod init_ask_tests;
#[cfg(test)]
mod typed_ask_tests;
#[cfg(test)]
mod xmss_ask_tests;

pub(in crate::ui) use init_ask::InitAsk;
pub(in crate::ui) use number::number_name;
pub(in crate::ui) use typed_ask::TypedAsk;
pub(in crate::ui) use xmss_ask::{XmssAsk, XmssQuestionModal};

/// What holds an entry of the list, as its chip names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::ui) enum Holder {
    /// An account: a recovery phrase kept once.
    Seed,
    /// A Squads multisig.
    Multisig,
    /// A key in this vault, standalone.
    Key,
    /// A key on another device.
    Offline,
    /// A key on a hardware wallet.
    Hardware,
    /// A Vector wallet whose key is in its own record or elsewhere: none
    /// that a key here controls, which is listed under that key.
    Vector,
    /// A programmatic signer whose key is not in this vault.
    Signer,
}

impl Holder {
    /// Every holder, in the order the filter lists them.
    pub(in crate::ui) const ALL: [Holder; 7] = [
        Holder::Seed,
        Holder::Multisig,
        Holder::Key,
        Holder::Offline,
        Holder::Hardware,
        Holder::Vector,
        Holder::Signer,
    ];

    /// The chip's word, which the filter shows too.
    pub(in crate::ui) fn word(self) -> &'static str {
        match self {
            Holder::Seed => "seed",
            Holder::Multisig => "multisig",
            Holder::Key => "key",
            Holder::Offline => "offline",
            Holder::Hardware => "hardware",
            Holder::Vector => "vector",
            Holder::Signer => "signer",
        }
    }

    /// What the filter's pill says of it, for a pointer resting on it.
    pub(in crate::ui) fn title(self) -> &'static str {
        match self {
            Holder::Seed => "Accounts: a recovery phrase, and the wallets made from it",
            Holder::Multisig => "Multisigs, which act when enough of their members approve",
            Holder::Key => "Keys kept in this vault, each on its own",
            Holder::Offline => "Keys kept on another device, which signs what this one prepares",
            Holder::Hardware => "Keys on a hardware wallet",
            Holder::Vector => "Vector wallets that hold their own key, or whose key is elsewhere",
            Holder::Signer => "Programmatic signers whose key is not in this vault",
        }
    }
}

/// What holds a wallet that is an entry of its own.
pub(in crate::ui) fn holder_of(wallet: &WalletSummary) -> Holder {
    match &wallet.contract {
        Some(WalletKind::Squads { .. }) => Holder::Multisig,
        Some(WalletKind::Programmatic { protocol, .. }) => match protocol {
            Protocol::Vector { .. } => Holder::Vector,
            Protocol::Ed25519Signer { .. } => Holder::Signer,
        },
        Some(
            WalletKind::Offline { .. }
            | WalletKind::Keypair { .. }
            | WalletKind::Seed { .. }
            | WalletKind::Hardware { .. }
            | WalletKind::TypedSigner { .. },
        )
        | None => match wallet.class {
            WalletClass::Hot => Holder::Key,
            WalletClass::Offline => Holder::Offline,
            WalletClass::Hardware => Holder::Hardware,
            // A smart contract wallet always has its settings in `contract`.
            WalletClass::SmartContract => Holder::Signer,
        },
    }
}

/// The chip of a wallet that is an entry of its own: its holder's word, and
/// a multisig's threshold.
pub(in crate::ui) fn chip_of(wallet: &WalletSummary) -> String {
    let holder = holder_of(wallet);
    match &wallet.contract {
        Some(WalletKind::Squads {
            members, threshold, ..
        }) if !members.is_empty() => {
            format!("{} · {threshold} of {}", holder.word(), members.len())
        }
        _ => holder.word().to_string(),
    }
}

/// One entry of the list.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) enum Entry {
    Account(AccountView),
    Wallet {
        wallet: Box<WalletSummary>,
        /// The signers and Vector wallets this wallet's key controls, in
        /// the order they were added. Empty for any wallet but a key.
        under: Vec<WalletSummary>,
    },
}

impl Entry {
    /// What holds the entry. What is listed under it goes with it.
    pub(in crate::ui) fn holder(&self) -> Holder {
        match self {
            Entry::Account(_) => Holder::Seed,
            Entry::Wallet { wallet, .. } => holder_of(wallet),
        }
    }
}

/// An account and its wallets, by number.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) struct AccountView {
    /// As the view keeps it: never its seed.
    pub seed: SeedRecord,
    /// Number 0 first, when there is one, then the sub-accounts in order.
    pub numbers: Vec<NumberView>,
    /// Its wallets at a path of the person's own, of no number (D23).
    pub other: OtherPaths,
}

/// One number of an account: 0 for the account itself, 1 and up for its
/// sub-accounts.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) struct NumberView {
    pub index: u32,
    /// Its keys as kept, when the number is open.
    pub sub: Option<SubAccount>,
    /// The wallets of its kinds, in the kinds' order.
    pub kinds: Vec<(SeedKind, WalletSummary)>,
    /// Wallets of this number at a path of their own: not one of its kinds.
    pub paths: Vec<WalletSummary>,
    /// Signers and Vector wallets of no account whose authority is a wallet
    /// of this number: added before the account was, or by hand. They are
    /// not the account's, so removing it keeps them.
    pub controlled: Vec<WalletSummary>,
}

impl NumberView {
    /// The kinds whose wallets are here, as the rules of `seed_rows` read
    /// them.
    pub(in crate::ui) fn here(&self) -> Vec<SeedKind> {
        self.kinds.iter().map(|(kind, _)| *kind).collect()
    }

    /// What the number keeps of its defaults: its record, or for a number
    /// not open here, one with nothing chosen.
    fn rules(&self) -> SubAccount {
        self.sub
            .clone()
            .unwrap_or_else(|| SubAccount::from_key(self.index, Default::default()))
    }

    /// The kind that stands for this number (`SubAccount::number_default`).
    /// `None` when no key of it has a wallet here.
    pub(in crate::ui) fn default_kind(&self) -> Option<SeedKind> {
        self.rules().number_default(&self.here())
    }

    /// Whether `kind` is added here.
    pub(in crate::ui) fn has(&self, kind: SeedKind) -> bool {
        self.kinds.iter().any(|(added, _)| *added == kind)
    }

    /// The wallet of `kind`, when it is added here.
    pub(in crate::ui) fn wallet(&self, kind: SeedKind) -> Option<&WalletSummary> {
        self.kinds
            .iter()
            .find(|(added, _)| *added == kind)
            .map(|(_, wallet)| wallet)
    }

    /// The public key of `scheme` added here, when it is. Not the Ed25519
    /// key, which is the Key's.
    pub(in crate::ui) fn key(&self, scheme: SchemeId) -> Option<&[u8]> {
        self.sub.as_ref()?.key(scheme)
    }

    /// The rows of the number's card, one per key (D27): the Ed25519 key's
    /// when any of its wallets is here, then each post-quantum key added or
    /// whose Vector wallet is here, in [`SEED_SCHEMES`]' order. Each holds
    /// that key's wallets, which of them stands for the key, whether that
    /// one is the number's default, and for the Ed25519 key the wallets of
    /// no account its own wallet controls.
    pub(in crate::ui) fn rows(&self) -> Vec<KeyRowView> {
        let here = self.here();
        let rules = self.rules();
        let number_default = rules.number_default(&here);
        key_order()
            .filter_map(|scheme| {
                let wallets: Vec<(SeedKind, WalletSummary)> = key_kinds(scheme)
                    .into_iter()
                    .filter_map(|kind| Some((kind, self.wallet(kind)?.clone())))
                    .collect();
                let public = match scheme {
                    SchemeId::Ed25519 => None,
                    SchemeId::MlDsa44 | SchemeId::Falcon512 | SchemeId::Xmss | SchemeId::Mayo2 => {
                        self.key(scheme).map(<[u8]>::to_vec)
                    }
                };
                if wallets.is_empty() && public.is_none() {
                    return None;
                }
                let default = rules.key_default(scheme, &here);
                let controlled = match self
                    .wallet(SeedKind::Key)
                    .filter(|_| scheme == SchemeId::Ed25519)
                {
                    Some(key) => self
                        .controlled
                        .iter()
                        .filter(|wallet| authority_of(wallet) == Some(key.id))
                        .cloned()
                        .collect(),
                    None => Vec::new(),
                };
                Some(KeyRowView {
                    scheme,
                    public,
                    wallets,
                    default,
                    number_default: default.is_some() && default == number_default,
                    controlled,
                })
            })
            .collect()
    }

    /// The lines of the number's card after its rows: a kind no key's row
    /// holds (none today, kept so none is lost), the wallets at paths of
    /// their own, and those its wallets control that no row lists.
    pub(in crate::ui) fn loose(&self) -> Vec<WalletSummary> {
        let in_rows: Vec<SeedKind> = key_order().flat_map(key_kinds).collect();
        let key = self.wallet(SeedKind::Key).map(|wallet| wallet.id);
        self.kinds
            .iter()
            .filter(|(kind, _)| !in_rows.contains(kind))
            .map(|(_, wallet)| wallet.clone())
            .chain(self.paths.iter().cloned())
            .chain(
                self.controlled
                    .iter()
                    .filter(|wallet| key.is_none() || authority_of(wallet) != key)
                    .cloned(),
            )
            .collect()
    }

    /// The default wallet, when one is here.
    pub(in crate::ui) fn default_wallet(&self) -> Option<&WalletSummary> {
        self.wallet(self.default_kind()?)
    }

    /// How many rows have a wallet to stand for the number: more than one,
    /// and the number's "Make default" has something to choose.
    pub(in crate::ui) fn default_choices(&self) -> usize {
        self.rows()
            .iter()
            .filter(|row| row.default.is_some())
            .count()
    }

    /// Every wallet the number's card lists: its kinds, its wallets at
    /// paths of their own, then the ones its keys control.
    pub(in crate::ui) fn shown(&self) -> impl Iterator<Item = &WalletSummary> {
        self.kinds
            .iter()
            .map(|(_, wallet)| wallet)
            .chain(&self.paths)
            .chain(&self.controlled)
    }

    /// What a folded card keeps: the header of the row that holds its
    /// default wallet, or with no row that has a wallet, the first line
    /// after the rows.
    pub(in crate::ui) fn folded(&self) -> Folded {
        if let Some(row) = self.rows().into_iter().find(|row| row.number_default) {
            return Folded::Row(Box::new(row));
        }
        match self.loose().into_iter().next() {
            Some(wallet) => Folded::Wallet(Box::new(wallet)),
            None => Folded::Nothing,
        }
    }

    /// What the `current` chip on this number's card says, when the wallet
    /// the app is acting as is one of the wallets it lists.
    pub(in crate::ui) fn current_title(&self, current: Option<WalletId>) -> Option<String> {
        let current = current?;
        let wallet = self.shown().find(|wallet| wallet.id == current)?;
        if self
            .default_wallet()
            .is_some_and(|wallet| wallet.id == current)
        {
            return Some(CURRENT_DEFAULT.into());
        }
        Some(format!("Acting as {}", acting_as(wallet)))
    }

    /// What the + menu offers, in its order, each with whether it was
    /// closed here, which is listed but not added again: first the keys not
    /// added (each post-quantum scheme, and "Ed25519" where the Ed25519
    /// key's wallet is not here), then the wallets not added whose key is
    /// here. An ML-DSA-44 key is added with its own wallet, so that wallet
    /// is no entry of its own: it is listed, in the key's place and under
    /// the key's name, only where the key is here without it.
    pub(in crate::ui) fn to_add(&self) -> Vec<(Addable, bool)> {
        let mut out = Vec::new();
        if !self.has(SeedKind::Key) {
            out.push((Addable::Wallet(SeedKind::Key), false));
        }
        for scheme in SEED_SCHEMES {
            let own = SeedKind::TypedSigner { scheme };
            if self.key(scheme).is_none() {
                out.push((Addable::Key(scheme), false));
            } else if kinds_offered().contains(&own) && !self.has(own) {
                out.push((Addable::Wallet(own), false));
            }
        }
        for kind in kinds_offered() {
            let key_here = match kind {
                // Listed above, with the keys.
                SeedKind::Key | SeedKind::TypedSigner { .. } => continue,
                SeedKind::Signer => true,
                SeedKind::Vector { scheme } => match scheme {
                    SchemeId::Ed25519 => true,
                    SchemeId::MlDsa44 | SchemeId::Falcon512 | SchemeId::Xmss | SchemeId::Mayo2 => {
                        self.key(scheme).is_some()
                    }
                },
            };
            if key_here && !self.has(kind) {
                out.push((Addable::Wallet(kind), self.closed(kind)));
            }
        }
        out
    }

    /// Whether `kind` was closed on chain here, and so is not added again.
    pub(in crate::ui) fn closed(&self, kind: SeedKind) -> bool {
        let stateful = match kind {
            SeedKind::Vector { scheme } => scheme.is_stateful(),
            SeedKind::Key | SeedKind::Signer | SeedKind::TypedSigner { .. } => false,
        };
        stateful
            && self
                .sub
                .as_ref()
                .is_some_and(|sub| sub.closed.contains(&kind))
    }
}

/// What a folded number card keeps: see [`NumberView::folded`].
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) enum Folded {
    Row(Box<KeyRowView>),
    Wallet(Box<WalletSummary>),
    Nothing,
}

/// One key of a number, as one row of its card (D27).
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) struct KeyRowView {
    pub scheme: SchemeId,
    /// A post-quantum key's public key, when it is added. `None` for the
    /// Ed25519 key, whose own wallet's address is the key.
    pub public: Option<Vec<u8>>,
    /// The key's wallets here, its own first.
    pub wallets: Vec<(SeedKind, WalletSummary)>,
    /// The one that stands for the key, which its header shows. `None` for
    /// a post-quantum key with no wallet here, whose header is its hash.
    pub default: Option<SeedKind>,
    /// That one is the number's default wallet too.
    pub number_default: bool,
    /// Wallets of no account that the key's own wallet controls: listed in
    /// the row, after its own, and never its default.
    pub controlled: Vec<WalletSummary>,
}

/// A line inside a key's row, under its header.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) enum RowLine {
    /// A wallet of the key, or one of no account it controls (`kind`
    /// `None`), with its chips.
    Wallet {
        wallet: Box<WalletSummary>,
        chips: Vec<LineChip>,
    },
    /// A post-quantum key's own line, where its Vector wallet heads the
    /// row: the SHA-256 of its public key, or for an ML-DSA-44 key whose
    /// own wallet is not here (its seed is on another device), its address.
    Key,
}

/// The chip at the start of a wallet's line: its word, and what it says in
/// full for a pointer resting on it. A line has one (D32).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineChip {
    pub word: String,
    pub title: String,
}

impl KeyRowView {
    /// The wallet its header shows, with its kind.
    pub(in crate::ui) fn head(&self) -> Option<(SeedKind, &WalletSummary)> {
        let kind = self.default?;
        self.wallets
            .iter()
            .find(|(added, _)| *added == kind)
            .map(|(kind, wallet)| (*kind, wallet))
    }

    /// The chip its header leads with (D32): that of the wallet it shows
    /// ([`row_chip`]), which names the key's scheme, or with no wallet the
    /// scheme alone.
    pub(in crate::ui) fn head_chips(&self) -> Vec<LineChip> {
        match self.head() {
            Some((kind, wallet)) => vec![row_chip(kind, &wallet.label)],
            None => vec![key_chip(self.scheme)],
        }
    }

    /// Whether the key's own wallet, at the address it signs for itself,
    /// is here: then the key has no line of its own.
    pub(in crate::ui) fn has_own_wallet(&self) -> bool {
        self.wallets
            .iter()
            .any(|(kind, _)| matches!(kind, SeedKind::TypedSigner { .. }))
    }

    /// The lines under its header: its other wallets, then for a
    /// post-quantum key whose Vector wallet heads the row, the key's own
    /// line, then the wallets of no account it controls. A key whose own
    /// wallet is here has no line: that wallet's is the key's.
    pub(in crate::ui) fn inside(&self) -> Vec<RowLine> {
        let mut out: Vec<RowLine> = self
            .wallets
            .iter()
            .filter(|(kind, _)| Some(*kind) != self.default)
            .map(|(kind, wallet)| RowLine::Wallet {
                chips: vec![row_chip(*kind, &wallet.label)],
                wallet: Box::new(wallet.clone()),
            })
            .collect();
        if self.public.is_some() && self.head().is_some() && !self.has_own_wallet() {
            out.push(RowLine::Key);
        }
        out.extend(self.controlled.iter().map(|wallet| RowLine::Wallet {
            chips: vec![LineChip {
                word: compact_chip(wallet),
                title: wallet.label.clone(),
            }],
            wallet: Box::new(wallet.clone()),
        }));
        out
    }
}

/// The chip of a post-quantum key's own line: its scheme, and that the key
/// is no wallet. An ML-DSA-44 key has such a line only where its wallet is
/// not here, on a device without its account's recovery phrase.
pub(in crate::ui) fn key_chip(scheme: SchemeId) -> LineChip {
    let label = scheme.label();
    let title = if TYPED_SIGNER_SCHEMES.contains(&scheme) {
        format!("{label} key, by the address it signs for itself ({TYPED_SIGNER_PROPOSAL}). Its wallet is on the device that holds its account's recovery phrase.")
    } else {
        format!("{label} key. It is no wallet.")
    };
    LineChip {
        word: label.into(),
        title,
    }
}

/// The one chip of an account's wallet on its line (D32), which says what
/// it is and the scheme of its key: "Ed25519" for the key's own wallet,
/// whose address is the key; "EPS · Ed25519" for its programmatic signer;
/// "Vector · Falcon-512" for a Vector wallet ([`SeedKind::chip`]).
pub(in crate::ui) fn row_chip(kind: SeedKind, label: &str) -> LineChip {
    let scheme = kind.key_scheme().label();
    let what = match kind {
        SeedKind::Key => format!("The {scheme} key's own wallet: its address is the key"),
        SeedKind::Signer => format!("{scheme} programmatic signer"),
        SeedKind::Vector { .. } => format!("Vector wallet of its {scheme} key"),
        SeedKind::TypedSigner { .. } => format!(
            "The {scheme} key, a wallet of its own: the key signs for its address itself ({TYPED_SIGNER_PROPOSAL})"
        ),
    };
    LineChip {
        word: kind.chip(),
        title: format!("{what}: {label}"),
    }
}

/// The wallet whose key a signer or a Vector wallet answers to, when it is
/// a wallet here.
fn authority_of(wallet: &WalletSummary) -> Option<WalletId> {
    match wallet.contract.as_ref()? {
        WalletKind::Programmatic { authority, .. } => authority.wallet(),
        WalletKind::Squads { .. }
        | WalletKind::Offline { .. }
        | WalletKind::Keypair { .. }
        | WalletKind::Seed { .. }
        | WalletKind::Hardware { .. }
        | WalletKind::TypedSigner { .. } => None,
    }
}

/// What the + of a number adds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum Addable {
    /// A post-quantum key. A Falcon-512, XMSS or MAYO-2 key is no wallet;
    /// an ML-DSA-44 key comes with its wallet, at its own address.
    Key(SchemeId),
    /// A wallet of a key here. `SeedKind::Key` is the Ed25519 key's, and
    /// `SeedKind::TypedSigner` an ML-DSA-44 key's own, offered only where
    /// the key is here without it.
    Wallet(SeedKind),
}

impl Addable {
    /// Its name in the + menu: "ML-DSA-44", "Ed25519", "EPS · Ed25519", "Vector ·
    /// XMSS". A key and a key's own wallet are named by their scheme: an
    /// ML-DSA-44 key and its wallet are one entry, under one name.
    pub(in crate::ui) fn label(self) -> String {
        match self {
            Addable::Key(scheme) => scheme.label().to_string(),
            Addable::Wallet(kind) => kind.chip(),
        }
    }
}

/// The `current` chip's tip, on the card of the number whose default wallet
/// the app is acting as.
pub(in crate::ui) const CURRENT_DEFAULT: &str = "The app is acting as this one's default wallet";

/// The wallet of a number's card, as "Acting as …" names it: "its
/// programmatic signer",
/// "its wallet at m/44'/501'/1'", or the name of one its key controls.
fn acting_as(wallet: &WalletSummary) -> String {
    match (wallet.seed_kind, path_of(wallet)) {
        (Some(SeedKind::Key), _) => "its Ed25519 key".to_string(),
        (Some(SeedKind::Signer), _) => "its programmatic signer".to_string(),
        (Some(kind @ SeedKind::Vector { .. }), _) => format!("its {}", kind.label()),
        (Some(kind @ SeedKind::TypedSigner { .. }), _) => {
            format!("its {} wallet", kind.label())
        }
        (None, Some(path)) => format!("its wallet at {path}"),
        (None, None) => wallet.label.clone(),
    }
}

/// A wallet's path of its own, as its account keeps it.
fn path_of(wallet: &WalletSummary) -> Option<String> {
    wallet
        .source
        .as_ref()
        .and_then(|source| source.path.clone())
        .or_else(|| wallet.derivation_path.clone())
}

/// The chip of a wallet on a compact row of an account's card, in place of
/// its name: its kind, its path where it has one of its own, or for a
/// wallet its key controls, the chip of what holds it.
pub(in crate::ui) fn compact_chip(wallet: &WalletSummary) -> String {
    match (wallet.seed_kind, path_of(wallet)) {
        (Some(kind), _) => kind.chip(),
        (None, Some(path)) => path,
        (None, None) => chip_of(wallet),
    }
}

/// Whether a number's card has a + : something is left to add, and it can
/// be added here (the vault is open and holds the account's phrase).
pub(in crate::ui) fn offers_add(to_add: &[(Addable, bool)], held: bool, locked: bool) -> bool {
    held && !locked && to_add.iter().any(|(_, closed)| !closed)
}

impl AccountView {
    /// Its number 0, when it has one.
    pub(in crate::ui) fn own(&self) -> Option<&NumberView> {
        self.numbers.iter().find(|number| number.index == 0)
    }

    /// What the `current` chip on the account's own header says: when its
    /// number 0 holds the wallet the app is acting as, or when the card is
    /// collapsed and one of its sub-accounts or its Other paths card does,
    /// which is then hidden.
    pub(in crate::ui) fn current_title(
        &self,
        current: Option<WalletId>,
        collapsed: bool,
    ) -> Option<String> {
        if let Some(title) = self.own().and_then(|own| own.current_title(current)) {
            return Some(title);
        }
        if !collapsed {
            return None;
        }
        if let Some(title) = self.other.current_title(current) {
            return Some(title);
        }
        self.numbers
            .iter()
            .filter(|number| number.index > 0)
            .find_map(|number| {
                let wallet = number.shown().find(|wallet| Some(wallet.id) == current)?;
                let what = if number.default_wallet().map(|w| w.id) == current {
                    "its default wallet".to_string()
                } else {
                    acting_as(wallet)
                };
                let name = number::sub_phrase(
                    number.index,
                    number.sub.as_ref().and_then(|sub| sub.label.as_deref()),
                );
                Some(format!("Acting as {name}: {what}"))
            })
    }
}

/// What is collapsed on the Wallets screen: an account by its id, a
/// sub-account by its id and number. Kept while the app runs, and between
/// runs where the page keeps the theme, in `localStorage`.
static COLLAPSED: GlobalSignal<Option<std::collections::HashSet<String>>> = Signal::global(|| None);

const COLLAPSED_KEY: &str = "airlock.wallets.collapsed";

/// The key of an account's card (`None`) or a sub-account's.
pub(in crate::ui) fn fold_key(seed: SeedId, number: Option<u32>) -> String {
    match number {
        Some(number) => format!("{seed}/{number}"),
        None => seed.to_string(),
    }
}

/// Read what was collapsed in an earlier run, once per run.
pub(in crate::ui) fn use_collapsed_store() {
    use_future(|| async move {
        if COLLAPSED.peek().is_some() {
            return;
        }
        let stored = app_ui_kit::platform::eval(format!(
            r#"let value = ""; try {{ value = localStorage.getItem("{COLLAPSED_KEY}") ?? ""; }} catch (_) {{}} return value;"#
        ))
        .await;
        let read: std::collections::HashSet<String> = stored
            .ok()
            .and_then(|value| value.as_str().map(str::to_string))
            .unwrap_or_default()
            .split(',')
            .filter(|key| !key.is_empty())
            .map(str::to_string)
            .collect();
        // A toggle before the read came back wins.
        if COLLAPSED.peek().is_none() {
            *COLLAPSED.write() = Some(read);
        }
    });
}

/// Whether the card at `key` is collapsed.
pub(in crate::ui) fn is_collapsed(key: &str) -> bool {
    COLLAPSED
        .read()
        .as_ref()
        .is_some_and(|set| set.contains(key))
}

/// Collapse or expand the card at `key`, and keep it.
pub(in crate::ui) fn toggle_collapsed(key: &str) {
    let mut all = COLLAPSED.write();
    let set = all.get_or_insert_with(Default::default);
    if !set.remove(key) {
        set.insert(key.to_string());
    }
    // The keys are hex, digits and slashes: nothing to escape.
    let value = set.iter().cloned().collect::<Vec<_>>().join(",");
    let _ = app_ui_kit::platform::eval(format!(
        r#"try {{ localStorage.setItem("{COLLAPSED_KEY}", "{value}"); }} catch (_) {{}}"#
    ));
}

/// The chevron that collapses a card of the list to its header and its
/// default wallet's line, and expands it again.
#[component]
pub(in crate::ui) fn FoldButton(fold: String, name: String) -> Element {
    let collapsed = is_collapsed(&fold);
    rsx! {
        button { class: "ghost icon-btn sm seed-fold",
            r#type: "button",
            title: if collapsed { "Show all its wallets" } else { "Show only its default wallet" },
            aria_label: "Wallets of {name}",
            aria_expanded: "{!collapsed}",
            onclick: move |_| toggle_collapsed(&fold),
            Icon { glyph: Glyph::ChevronRight }
        }
    }
}

/// The `current` chip on an account's or a sub-account's header.
#[component]
pub(in crate::ui) fn CardCurrentChip(title: String) -> Element {
    rsx! {
        span { class: "chip selected", title: "{title}",
            Icon { glyph: Glyph::Check }
            "current"
        }
    }
}

/// Where a kind sits among the others of its number: the Ed25519 key's
/// wallet and what it controls, then each scheme's Vector wallet in
/// [`SEED_SCHEMES`]' order.
fn kind_rank(kind: SeedKind) -> u8 {
    match kind {
        SeedKind::Key => 0,
        SeedKind::Signer => 1,
        // A key's own wallet comes before its Vector wallet.
        SeedKind::TypedSigner { scheme } => 2 + 2 * scheme_rank(scheme),
        SeedKind::Vector { scheme } => 3 + 2 * scheme_rank(scheme),
    }
}

fn scheme_rank(scheme: SchemeId) -> u8 {
    match scheme {
        SchemeId::Ed25519 => 0,
        SchemeId::MlDsa44 => 1,
        SchemeId::Falcon512 => 2,
        SchemeId::Xmss => 3,
        SchemeId::Mayo2 => 4,
    }
}

/// The kinds a number of an account can have on this device, in their
/// order: the Key, its Signer, and a Vector wallet of each scheme an account
/// makes and this build signs with.
pub(in crate::ui) fn kinds_offered() -> Vec<SeedKind> {
    let mut out = vec![SeedKind::Key, SeedKind::Signer];
    let schemes = std::iter::once(SchemeId::Ed25519).chain(SEED_SCHEMES);
    for scheme in schemes {
        // A key's own wallet, for a scheme that signs a transaction itself.
        if TYPED_SIGNER_SCHEMES.contains(&scheme) && signs_here(scheme) {
            out.push(SeedKind::TypedSigner { scheme });
        }
        if scheme_offered(scheme) && signs_here(scheme) {
            out.push(SeedKind::Vector { scheme });
        }
    }
    out
}

/// The list: accounts, multisigs and standalone wallets, in the order they
/// were added. An account stands where its first wallet was added; one with
/// no wallet yet comes last, in the order of the accounts.
///
/// A signer or a Vector wallet that a key here controls is no entry of its
/// own: it is listed under that key, or under the key's number when the key
/// is of an account. See [`controller`].
pub(in crate::ui) fn entries(wallets: &[WalletSummary], seeds: &[SeedRecord]) -> Vec<Entry> {
    // Where each wallet a key controls goes, by the wallet's place.
    let controllers: Vec<Option<Controller>> = wallets
        .iter()
        .map(|wallet| controller(wallet, wallets, seeds))
        .collect();
    let mut out = Vec::new();
    let mut placed: Vec<SeedId> = Vec::new();
    for (wallet, controlled) in wallets.iter().zip(&controllers) {
        if controlled.is_some() {
            continue;
        }
        match of_account(wallet, seeds) {
            Some(seed) if placed.contains(&seed) => {}
            Some(seed) => {
                placed.push(seed);
                if let Some(record) = seeds.iter().find(|record| record.id == seed) {
                    out.push(Entry::Account(account_view(record, wallets, &controllers)));
                }
            }
            None => out.push(Entry::Wallet {
                under: wallets
                    .iter()
                    .zip(&controllers)
                    .filter(|(_, controlled)| **controlled == Some(Controller::Key(wallet.id)))
                    .map(|(other, _)| other.clone())
                    .collect(),
                wallet: Box::new(wallet.clone()),
            }),
        }
    }
    for record in seeds {
        if !placed.contains(&record.id) {
            out.push(Entry::Account(account_view(record, wallets, &controllers)));
        }
    }
    out
}

/// The account of this vault a wallet is of, when it is of one.
fn of_account(wallet: &WalletSummary, seeds: &[SeedRecord]) -> Option<SeedId> {
    wallet
        .source
        .as_ref()
        .filter(|source| seeds.iter().any(|seed| seed.id == source.seed))
        .map(|source| source.seed)
}

/// Where a wallet listed under a key is listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Controller {
    /// Under this standalone key's row.
    Key(WalletId),
    /// Under this number of an account, after its wallets at paths of their
    /// own.
    Number(SeedId, u32),
    /// On this account's Other paths card, after its wallets.
    OtherPaths(SeedId),
}

/// Where `wallet` is listed when a key here controls it: a programmatic
/// signer or a Vector wallet of no account, whose authority is a wallet of
/// this vault that holds a key (here, on another device or on a hardware
/// wallet). `None` when it is an entry of its own, or a kind of an account.
fn controller(
    wallet: &WalletSummary,
    wallets: &[WalletSummary],
    seeds: &[SeedRecord],
) -> Option<Controller> {
    if of_account(wallet, seeds).is_some() {
        return None;
    }
    let authority = match wallet.contract.as_ref()? {
        WalletKind::Programmatic {
            protocol: Protocol::Ed25519Signer { .. } | Protocol::Vector { .. },
            authority,
            ..
        } => authority.wallet()?,
        WalletKind::Squads { .. }
        | WalletKind::Offline { .. }
        | WalletKind::Keypair { .. }
        | WalletKind::Seed { .. }
        | WalletKind::Hardware { .. }
        | WalletKind::TypedSigner { .. } => return None,
    };
    let key = wallets
        .iter()
        .find(|other| other.id == authority && other.id != wallet.id)?;
    match key.class {
        WalletClass::Hot | WalletClass::Offline | WalletClass::Hardware => {}
        // A wallet with no key of its own controls nothing.
        WalletClass::SmartContract => return None,
    }
    Some(match of_account(key, seeds) {
        Some(seed) => match key.source.as_ref()?.number() {
            Some(sub) => Controller::Number(seed, sub),
            None => Controller::OtherPaths(seed),
        },
        None => Controller::Key(key.id),
    })
}

fn account_view(
    record: &SeedRecord,
    wallets: &[WalletSummary],
    controllers: &[Option<Controller>],
) -> AccountView {
    // Only the wallets of a number: those of none are on Other paths.
    let mine: Vec<&WalletSummary> = wallets
        .iter()
        .filter(|wallet| {
            wallet
                .source
                .as_ref()
                .is_some_and(|source| source.seed == record.id && source.number().is_some())
        })
        .collect();
    let controlled: Vec<(u32, &WalletSummary)> = wallets
        .iter()
        .zip(controllers)
        .filter_map(|(wallet, controlled)| match (*controlled)? {
            Controller::Number(seed, sub) if seed == record.id => Some((sub, wallet)),
            Controller::Number(..) | Controller::OtherPaths(_) | Controller::Key(_) => None,
        })
        .collect();
    let mut indices: Vec<u32> = record.subs.iter().map(|sub| sub.index).collect();
    indices.extend(
        mine.iter()
            .filter_map(|wallet| Some(wallet.source.as_ref()?.sub)),
    );
    indices.sort_unstable();
    indices.dedup();
    let numbers = indices
        .into_iter()
        .map(|index| {
            let at: Vec<&WalletSummary> = mine
                .iter()
                .copied()
                .filter(|wallet| wallet.source.as_ref().is_some_and(|s| s.sub == index))
                .collect();
            let mut kinds: Vec<(SeedKind, WalletSummary)> = at
                .iter()
                .filter_map(|wallet| Some((wallet.seed_kind?, (*wallet).clone())))
                .collect();
            kinds.sort_by_key(|(kind, _)| kind_rank(*kind));
            let paths = at
                .iter()
                .filter(|wallet| wallet.seed_kind.is_none())
                .map(|wallet| (*wallet).clone())
                .collect();
            NumberView {
                index,
                sub: record.sub(index).cloned(),
                kinds,
                paths,
                controlled: controlled
                    .iter()
                    .filter(|(sub, _)| *sub == index)
                    .map(|(_, wallet)| (*wallet).clone())
                    .collect(),
            }
        })
        .collect();
    AccountView {
        seed: record.clone(),
        numbers,
        other: OtherPaths::of(record.id, wallets, controllers),
    }
}

/// The first 8 hex digits of an account's mark, which names it.
pub(in crate::ui) fn short_mark(seed: &SeedRecord) -> String {
    hex::encode(&seed.mark.0[..4])
}

/// A wallet's card, the one it has as an entry of its own, or with
/// `compact` its line on an account's card.
#[component]
pub(in crate::ui) fn WalletEntry(
    wallet: WalletSummary,
    current: bool,
    #[props(default)] chip: Option<String>,
    /// On an account's or a sub-account's card: the chips its line leads
    /// with, in place of the wallet's name. See [`WalletLine`].
    #[props(default)]
    compact: Option<Vec<LineChip>>,
    /// Inside the card, under its head: the wallets its key controls.
    #[props(default)]
    nested: Option<Element>,
) -> Element {
    match wallet.class {
        WalletClass::SmartContract => rsx! {
            ContractWalletRow { key: "{wallet.id}", wallet, current, chip, compact }
        },
        WalletClass::Hot | WalletClass::Offline | WalletClass::Hardware => rsx! {
            WalletRow { key: "{wallet.id}", wallet, current, chip, compact, nested }
        },
    }
}

/// A wallet's line led by `chips`, as an account's card draws it: a key's
/// row's header, a line inside it, or a line of its own.
#[component]
pub(in crate::ui) fn CompactLine(wallet: WalletSummary, chips: Vec<LineChip>) -> Element {
    rsx! {
        WalletEntry { wallet, current: false, compact: Some(chips) }
    }
}

/// A wallet of an account's card that is in no key's row, as an item of
/// its own: a wallet at a path of its own, or one its number controls.
#[component]
pub(in crate::ui) fn CompactEntry(wallet: WalletSummary) -> Element {
    let chips = vec![LineChip {
        word: compact_chip(&wallet),
        title: wallet.label.clone(),
    }];
    rsx! {
        li { class: "wallet-row wallet-compact",
            CompactLine { wallet, chips }
        }
    }
}

/// What the chain was found to have where the kinds of one number would be.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) enum StatusRead {
    Read(Vec<KindStatus>),
    Failed(String),
}

/// Which number a status or an Add is of: the network, so another cluster
/// reads again, the account and the number.
pub(in crate::ui) type NumberKey = (String, SeedId, u32);

/// What the list keeps while it is shown: each number's status, read once,
/// and the Add under way at each number, with what it was refused.
#[derive(Clone, Copy)]
pub(in crate::ui) struct SeedWork {
    pub statuses: Signal<HashMap<NumberKey, StatusRead>>,
    /// Numbers whose status is being read.
    pub reading: Signal<Vec<NumberKey>>,
    /// What is being added at a number.
    pub adding: Signal<HashMap<(SeedId, u32), Adding>>,
    /// Why an Add or another change at an account or a number was refused.
    pub errors: Signal<HashMap<(SeedId, u32), String>>,
    /// A post-quantum key just added, whose Vector wallet is asked about.
    pub asked: Signal<Option<KeyAsk>>,
    /// A signer or Vector wallet just added, whose setup on chain is asked
    /// about (D30). A newer one takes the place of one still open.
    pub init: Signal<Option<InitAsk>>,
    /// An XMSS wallet about to be added, which another copy of its words
    /// may hold: the person is asked first.
    pub xmss: Signal<Option<XmssAsk>>,
    /// An ML-DSA-44 key about to be added with its wallet, which signs in
    /// a transaction format that is still a proposal: the person is told
    /// first.
    pub typed: Signal<Option<TypedAsk>>,
}

/// What is under way at a number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum Adding {
    /// A sub-account, from the account's menu (kept at number 0).
    Sub,
    /// A wallet of one of its kinds.
    Kind(SeedKind),
    /// A post-quantum key.
    Key(SchemeId),
}

/// The key a dialog asks about adding the Vector wallet of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) struct KeyAsk {
    pub seed: SeedId,
    pub account_label: String,
    pub index: u32,
    pub scheme: SchemeId,
}

impl SeedWork {
    /// Keep a place for the list's work for as long as the Wallets screen.
    pub(in crate::ui) fn provide() -> SeedWork {
        let statuses = use_signal(HashMap::new);
        let reading = use_signal(Vec::new);
        let adding = use_signal(HashMap::new);
        let errors = use_signal(HashMap::new);
        let asked = use_signal(|| None);
        let init = use_signal(|| None);
        let xmss = use_signal(|| None);
        let typed = use_signal(|| None);
        use_context_provider(|| SeedWork {
            statuses,
            reading,
            adding,
            errors,
            asked,
            init,
            xmss,
            typed,
        })
    }

    /// Read the status of `key`'s number again, or for the first time. Once
    /// per number while the screen is open, and again after an Add: never in
    /// a loop. The answer outlives the row that asked.
    pub(in crate::ui) fn read(self, network: crate::state::online::Network, key: NumberKey) {
        let SeedWork {
            mut statuses,
            mut reading,
            ..
        } = self;
        if reading.peek().contains(&key) {
            return;
        }
        // What was read before is not shown for what may have changed.
        if let Ok(mut statuses) = statuses.try_write() {
            statuses.remove(&key);
        }
        reading.write().push(key.clone());
        crate::actions::spawn_app_task(async move {
            let found = network.seed_status(key.1, key.2).await;
            let read = match found {
                Ok(found) => StatusRead::Read(found),
                Err(err) => StatusRead::Failed(err),
            };
            // The screen may be gone by now: then nothing is kept.
            if let Ok(mut statuses) = statuses.try_write() {
                statuses.insert(key.clone(), read);
            }
            if let Ok(mut reading) = reading.try_write() {
                reading.retain(|other| *other != key);
            }
        });
    }

    pub(in crate::ui) fn set_error(self, at: (SeedId, u32), error: Option<String>) {
        let mut errors = self.errors;
        let Ok(mut errors) = errors.try_write() else {
            return;
        };
        match error {
            Some(error) => errors.insert(at, error),
            None => errors.remove(&at),
        };
    }

    pub(in crate::ui) fn set_adding(self, at: (SeedId, u32), what: Option<Adding>) {
        let mut adding = self.adding;
        let Ok(mut adding) = adding.try_write() else {
            return;
        };
        match what {
            Some(what) => adding.insert(at, what),
            None => adding.remove(&at),
        };
    }

    /// Ask about the Vector wallet of a key just added, or stop asking.
    pub(in crate::ui) fn ask(self, ask: Option<KeyAsk>) {
        let mut asked = self.asked;
        if let Ok(mut now) = asked.try_write() {
            *now = ask;
        };
    }

    /// Ask whether an XMSS wallet's key signed elsewhere before it is
    /// added, or stop asking.
    pub(in crate::ui) fn ask_xmss(self, ask: Option<XmssAsk>) {
        let mut xmss = self.xmss;
        if let Ok(mut now) = xmss.try_write() {
            *now = ask;
        };
    }

    /// Say what an ML-DSA-44 key's wallet is before they are added, or
    /// stop.
    pub(in crate::ui) fn ask_typed(self, ask: Option<TypedAsk>) {
        let mut typed = self.typed;
        if let Ok(mut now) = typed.try_write() {
            *now = ask;
        };
    }

    /// Ask whether to set up a wallet just added, or stop asking.
    pub(in crate::ui) fn ask_init(self, ask: Option<InitAsk>) {
        let mut init = self.init;
        if let Ok(mut now) = init.try_write() {
            *now = ask;
        };
    }
}

/// The status of `kind` in a number's read, in a few words, with whether it
/// needs care. `None` when the read says nothing of it.
pub(in crate::ui) fn status_words(
    read: &[KindStatus],
    kind: SeedKind,
) -> Option<(String, bool, Option<String>)> {
    let status = read.iter().find(|status| status.kind == kind)?;
    let balance = (status.lamports > 0).then(|| crate::ui::format_sol(status.lamports));
    Some(match &status.vector {
        Some(VectorState::Ready { leaves_left, .. }) => {
            let mut words = String::from("on chain");
            if let Some(left) = leaves_left {
                words.push_str(&format!(" · {left} leaves left"));
            }
            if let Some(balance) = balance {
                words.push_str(&format!(" · {balance}"));
            }
            (words, false, None)
        }
        Some(VectorState::PartWay { left, .. }) => (
            format!("part way · at least {left} left"),
            true,
            Some(part_way_words(*left)),
        ),
        Some(VectorState::Unusable(err)) => ("unusable".into(), true, Some(err.to_string())),
        Some(VectorState::Absent) | None => match balance {
            Some(balance) => (balance, false, None),
            None => ("nothing on chain".into(), false, None),
        },
    })
}

/// An account part way through its creation, `left` transactions to go as
/// planned now, in a sentence.
pub(in crate::ui) fn part_way_words(left: usize) -> String {
    format!(
        "Its account was begun, here or on another device, and {}. Initialize goes on with it.",
        crate::ui::wallets::kinds::still_to_come(left)
    )
}

/// The items of a menu on a row of the list: a menu under three dots on a
/// wider screen, and on a phone a sheet titled with the row's name, as a
/// wallet card's are. `items` takes the class and role of one item.
#[component]
pub(in crate::ui) fn RowMenu(
    title: String,
    items: Callback<(&'static str, Option<&'static str>), Element>,
) -> Element {
    let phone = crate::ui::use_phone_layout();
    let mut sheet_open = use_signal(|| false);
    if phone {
        return rsx! {
            button { class: "ghost icon-btn sm wallet-more",
                title: "More actions",
                aria_label: "More actions",
                aria_haspopup: "dialog",
                onclick: move |_| sheet_open.set(true),
                Icon { glyph: Glyph::More }
            }
            ActionSheet { open: sheet_open, title: title.clone(), label: "Actions of {title}",
                {items.call(("more-item", None))}
            }
        };
    }
    rsx! {
        PaneMenu { label: "More actions", glyph: Glyph::More, small: true,
            {items.call(("pane-menu-item", Some("menuitem")))}
        }
    }
}

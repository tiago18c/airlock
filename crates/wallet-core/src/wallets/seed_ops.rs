//! What the vault does with an account: add one from its seed, open its
//! sub-accounts, add each kind of wallet from it with nothing typed, rename
//! and remove it, and keep its default wallet and the kinds it closed.
//!
//! A wallet made from an account is an ordinary record that keeps its own
//! key, with a `source` naming the account and the number under it. The
//! roster's rules for adding a wallet apply to it as to any other.

use crate::book::address_book::Origin;
use crate::ids::{SeedId, WalletId};
use crate::keys::derive::{sub_account_path, Bip39Seed};
use crate::wallets::import::NewSigner;
use crate::wallets::record::{Authority, KeyPhrase, Protocol, WalletKind, WalletRecord};
use crate::wallets::roster::RosterError;
use crate::wallets::seeds::{SeedKind, SeedMark, SeedRecord, SeedSource, SubAccount};
use crate::wallets::typed_signer::{typed_scheme, TypedSignerError, TYPED_SIGNER_SCHEMES};
use crate::wallets::vault::VaultData;
use crate::wallets::vector::{self, SchemeId};
use solana_pubkey::Pubkey;
use wallet_vault::{SecretBytes, SecretString};

/// The post-quantum schemes an account makes keys of. Ed25519's key is the
/// sub-account's own.
pub const SEED_SCHEMES: [SchemeId; 4] = [
    SchemeId::MlDsa44,
    SchemeId::Falcon512,
    SchemeId::Xmss,
    SchemeId::Mayo2,
];

/// What removing an account does with its wallets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeedWallets {
    /// Remove them too.
    Remove,
    /// Keep them as standalone wallets. Their records hold their keys.
    Keep,
}

fn derive_err(err: impl std::fmt::Display) -> RosterError {
    RosterError::Derive(err.to_string())
}

impl VaultData {
    pub(crate) fn seed_record(&self, seed: SeedId) -> Result<&SeedRecord, RosterError> {
        self.seeds
            .iter()
            .find(|record| record.id == seed)
            .ok_or(RosterError::NoSuchSeed)
    }

    pub(crate) fn seed_record_mut(&mut self, seed: SeedId) -> Result<&mut SeedRecord, RosterError> {
        self.seeds
            .iter_mut()
            .find(|record| record.id == seed)
            .ok_or(RosterError::NoSuchSeed)
    }

    /// The seed of an account, which has to be on this device.
    pub(crate) fn seed_of(&self, seed: SeedId) -> Result<Bip39Seed, RosterError> {
        let record = self.seed_record(seed)?;
        record
            .seed()
            .ok_or_else(|| RosterError::SeedElsewhere(record.label.clone()))?
            .map_err(derive_err)
    }

    /// The account of `seed`: a new one, or the one already here with that
    /// mark. One already here keeps its label and `made_here`, and keeps
    /// the seed from now on when it came from another device without it:
    /// each ML-DSA-44 key it brought then gets its own wallet
    /// ([`Self::give_typed_signers`]).
    pub fn add_seed(
        &mut self,
        label: &str,
        seed: &Bip39Seed,
        made_here: bool,
    ) -> Result<SeedId, RosterError> {
        let mark = SeedMark(seed.mark());
        if let Some(known) = self.seeds.iter_mut().find(|record| record.mark == mark) {
            let id = known.id;
            if known.secret.is_none() {
                known.secret = Some(SecretBytes(seed.as_bytes().to_vec()));
                // Its ML-DSA-44 keys arrived with no wallet: each has one
                // from now on, as one added here does.
                self.give_typed_signers();
            }
            return Ok(id);
        }
        if label.trim().is_empty() {
            return Err(RosterError::NoLabel);
        }
        let record = SeedRecord::new(label, seed, made_here).map_err(derive_err)?;
        let id = record.id;
        self.seeds.push(record);
        Ok(id)
    }

    /// Make sure number `sub` of the account is open, with its Ed25519 key.
    /// No post-quantum key is made: each is added by itself, with
    /// [`Self::add_key`].
    pub fn open_sub(&mut self, seed: SeedId, sub: u32) -> Result<(), RosterError> {
        self.open_sub_with(seed, sub, &[])
    }

    /// Add the key of `scheme` at number `sub` of the account, opening the
    /// number when it is not open. It makes the key and keeps its public
    /// key, which takes a moment for XMSS, and nothing on chain. A key
    /// added already is left as it is.
    ///
    /// A key that signs for an address of its own (ML-DSA-44,
    /// [`TYPED_SIGNER_SCHEMES`]) is added with its wallet at that address,
    /// under its default name: to a person the key and that wallet are one
    /// thing. Answers the wallets added: that one, or none.
    ///
    /// Refused for Ed25519, whose key every number has from the start, for
    /// a scheme an account makes no key of, and when the account's seed is
    /// on another device. Nothing changes on a refusal.
    pub fn add_key(
        &mut self,
        seed: SeedId,
        sub: u32,
        scheme: SchemeId,
    ) -> Result<Vec<WalletId>, RosterError> {
        match scheme {
            SchemeId::Ed25519 => return Err(RosterError::KeyAlwaysThere),
            SchemeId::MlDsa44 | SchemeId::Falcon512 | SchemeId::Xmss | SchemeId::Mayo2 => {}
        }
        let record = self.seed_record(seed)?;
        if record.secret.is_none() {
            return Err(RosterError::SeedElsewhere(record.label.clone()));
        }
        // Worked on a copy, so that a refusal half way leaves nothing behind.
        let mut next = self.clone();
        next.open_sub_with(seed, sub, &[scheme])?;
        let added = next.give_typed_signer(seed, sub, scheme)?;
        *self = next;
        Ok(added.into_iter().collect())
    }

    /// Make sure the key of `scheme` at number `sub`, when it is kept there
    /// and signs for an address of its own, has its wallet at that address.
    /// Answers the wallet when it was added, or taken into the account from
    /// a standalone one. Nothing is done for a scheme with no such address,
    /// a key not kept, or a wallet already here.
    pub(crate) fn give_typed_signer(
        &mut self,
        seed: SeedId,
        sub: u32,
        scheme: SchemeId,
    ) -> Result<Option<WalletId>, RosterError> {
        let kind = SeedKind::TypedSigner { scheme };
        if !TYPED_SIGNER_SCHEMES.contains(&scheme) {
            return Ok(None);
        }
        if let Some(id) = self.seed_wallet(seed, sub, kind) {
            self.hold_typed_key(id, seed, sub, scheme)?;
            return Ok(None);
        }
        let account = self.seed_record(seed)?;
        let Some(open) = account.sub(sub).filter(|open| open.key(scheme).is_some()) else {
            return Ok(None);
        };
        let open = open.clone();
        let label = account.default_label(sub, kind);
        let tree = self.seed_of(seed)?;
        let source = SeedSource {
            seed,
            sub,
            path: None,
        };
        let id = self.add_typed_signer(&tree, &source, &open, scheme, &label)?;
        if let Some(opened) = self.seed_record_mut(seed)?.sub_mut(sub) {
            opened.note_opened(kind);
        }
        Ok(Some(id))
    }

    /// Give wallet `id`, the typed signer of the key of `scheme` at number
    /// `sub`, its private key when it had it elsewhere and the account's
    /// seed is here now: made from the seed again, and checked to be its
    /// key's. A wallet that holds its key already is left as it is.
    fn hold_typed_key(
        &mut self,
        id: WalletId,
        seed: SeedId,
        sub: u32,
        scheme: SchemeId,
    ) -> Result<(), RosterError> {
        let elsewhere = self
            .wallets
            .iter()
            .any(|wallet| wallet.id == id && wallet.kind.typed_signer_elsewhere());
        if !elsewhere {
            return Ok(());
        }
        let tree = self.seed_of(seed)?;
        let (_, secret) = vector::tree_key(&tree, scheme, sub, 0).map_err(derive_err)?;
        let wallet = self
            .wallets
            .iter_mut()
            .find(|wallet| wallet.id == id)
            .ok_or(RosterError::NoSuchSeed)?;
        wallet
            .kind
            .hold_typed_secret(&secret)
            .map_err(|err| RosterError::BadKey(err.to_string()))
    }

    /// Give every key of `scheme` with a typed signer address kept at
    /// number `sub` of an account whose seed is not here its wallet at that
    /// address, with its key elsewhere ([`WalletRecord::typed_signer_elsewhere`]):
    /// the address is derived here from the key, at the canonical bump. A
    /// standalone wallet at that address of the same kind is taken into the
    /// account, and a wallet of the number already here is left as it is.
    /// Answers the wallets added.
    pub(crate) fn give_typed_signers_elsewhere(
        &mut self,
        seed: SeedId,
        sub: u32,
    ) -> Result<Vec<WalletId>, RosterError> {
        let mut added = Vec::new();
        for scheme in TYPED_SIGNER_SCHEMES {
            let kind = SeedKind::TypedSigner { scheme };
            if self.seed_wallet(seed, sub, kind).is_some() {
                continue;
            }
            let account = self.seed_record(seed)?;
            let Some(key) = account
                .sub(sub)
                .and_then(|open| open.key(scheme))
                .map(<[u8]>::to_vec)
            else {
                continue;
            };
            let label = account.default_label(sub, kind);
            let mut wallet = WalletRecord::typed_signer_elsewhere(label, scheme, key)
                .map_err(|err| RosterError::BadKey(err.to_string()))?;
            let address = wallet
                .address()
                .ok_or_else(|| RosterError::BadKey(TypedSignerError::BadKey(scheme).to_string()))?;
            let source = SeedSource {
                seed,
                sub,
                path: None,
            };
            let standalone = self.wallets.iter_mut().find(|known| {
                known.source.is_none()
                    && known.address() == Some(address)
                    && known.kind.typed_signer().is_some()
            });
            if let Some(standalone) = standalone {
                standalone.source = Some(source);
            } else {
                if self
                    .wallets
                    .iter()
                    .any(|known| known.address() == Some(address))
                {
                    return Err(RosterError::Duplicate(address));
                }
                wallet.source = Some(source);
                added.push(wallet.id);
                self.wallets.push(wallet);
            }
            if let Some(opened) = self.seed_record_mut(seed)?.sub_mut(sub) {
                opened.note_opened(kind);
            }
        }
        Ok(added)
    }

    /// Give every ML-DSA-44 key of an account whose seed is here the wallet
    /// at its own address that it lacks: a vault from before a key was
    /// added with that wallet, where the person never added it, and an
    /// account whose seed arrived after its keys. Answers the wallets
    /// added. A key whose wallet cannot be made is left as it was, and
    /// tried again the next time.
    pub fn give_typed_signers(&mut self) -> Vec<WalletId> {
        let lacking: Vec<(SeedId, u32, SchemeId)> = self
            .seeds
            .iter()
            .filter(|account| account.secret.is_some())
            .flat_map(|account| {
                account.subs.iter().flat_map(move |open| {
                    TYPED_SIGNER_SCHEMES
                        .into_iter()
                        .filter(|scheme| open.key(*scheme).is_some())
                        .map(move |scheme| (account.id, open.index, scheme))
                })
            })
            .filter(|(seed, sub, scheme)| self.typed_signer_lacking(*seed, *sub, *scheme))
            .collect();
        let mut added = Vec::new();
        for (seed, sub, scheme) in lacking {
            let mut next = self.clone();
            match next.give_typed_signer(seed, sub, scheme) {
                Ok(Some(id)) => {
                    *self = next;
                    added.push(id);
                }
                // A wallet that had its key elsewhere holds it now.
                Ok(None) => *self = next,
                Err(_) => {}
            }
        }
        added
    }

    /// Whether [`Self::give_typed_signers`] has a key to look at: an
    /// account whose seed is here keeps an ML-DSA-44 key with no wallet at
    /// its own address. It derives nothing.
    pub fn lacks_typed_signers(&self) -> bool {
        self.seeds
            .iter()
            .filter(|account| account.secret.is_some())
            .any(|account| {
                account.subs.iter().any(|open| {
                    TYPED_SIGNER_SCHEMES.into_iter().any(|scheme| {
                        open.key(scheme).is_some()
                            && self.typed_signer_lacking(account.id, open.index, scheme)
                    })
                })
            })
    }

    /// Number `sub` of the account has no wallet of its key of `scheme` at
    /// the key's own address, or one whose key it had elsewhere.
    fn typed_signer_lacking(&self, seed: SeedId, sub: u32, scheme: SchemeId) -> bool {
        match self.seed_wallet(seed, sub, SeedKind::TypedSigner { scheme }) {
            None => true,
            Some(id) => self
                .wallets
                .iter()
                .any(|wallet| wallet.id == id && wallet.kind.typed_signer_elsewhere()),
        }
    }

    /// Remove the key of `scheme` at number `sub` of the account. Refused
    /// while its Vector wallet is here, which goes first. The key's own
    /// wallet, at its typed signer address, goes with it: they are one
    /// thing, and it is answered so that what named it can forget it.
    /// It can be added again from the same phrase, and is the same key at
    /// the same address. A key not added is no change.
    pub fn remove_key(
        &mut self,
        seed: SeedId,
        sub: u32,
        scheme: SchemeId,
    ) -> Result<Option<WalletId>, RosterError> {
        match scheme {
            SchemeId::Ed25519 => return Err(RosterError::KeyAlwaysThere),
            SchemeId::MlDsa44 | SchemeId::Falcon512 | SchemeId::Xmss | SchemeId::Mayo2 => {}
        }
        self.seed_record(seed)?;
        if let Some(wallet) = self.seed_wallet(seed, sub, SeedKind::Vector { scheme }) {
            let wallet = self
                .wallets
                .iter()
                .find(|record| record.id == wallet)
                .map(|record| record.label.clone())
                .unwrap_or_default();
            return Err(RosterError::KeyInUse {
                key: scheme.label(),
                wallet,
            });
        }
        let own = self.seed_wallet(seed, sub, SeedKind::TypedSigner { scheme });
        if let Some(own) = own {
            self.remove_wallet(own);
        }
        if let Some(open) = self.seed_record_mut(seed)?.sub_mut(sub) {
            open.drop_key(scheme);
        }
        Ok(own)
    }

    /// Open number `sub`, and make the keys of `schemes` not kept yet.
    fn open_sub_with(
        &mut self,
        seed: SeedId,
        sub: u32,
        schemes: &[SchemeId],
    ) -> Result<(), RosterError> {
        let record = self.seed_record(seed)?;
        let missing: Vec<SchemeId> = match record.sub(sub) {
            Some(open) => schemes
                .iter()
                .copied()
                .filter(|scheme| open.key(*scheme).is_none())
                .collect(),
            None => schemes.to_vec(),
        };
        if record.sub(sub).is_some() && missing.is_empty() {
            return Ok(());
        }
        let tree = self.seed_of(seed)?;
        let mut open = match self.seed_record(seed)?.sub(sub) {
            Some(open) => open.clone(),
            None => SubAccount::new(&tree, sub).map_err(derive_err)?,
        };
        for scheme in missing {
            let (public, _) = vector::tree_key(&tree, scheme, sub, 0).map_err(derive_err)?;
            open.keep_key(scheme, public);
        }
        self.seed_record_mut(seed)?.insert_sub(open);
        Ok(())
    }

    /// The first XMSS key of number `sub` of the account, whose account's
    /// address its wallet keeps: the one kept at the number, or made from
    /// the seed, which takes a moment (do it away from the window). Nothing
    /// changes.
    pub fn xmss_first_key(&self, seed: SeedId, sub: u32) -> Result<Vec<u8>, RosterError> {
        let record = self.seed_record(seed)?;
        if let Some(key) = record.sub(sub).and_then(|open| open.key(SchemeId::Xmss)) {
            return Ok(key.to_vec());
        }
        let tree = self.seed_of(seed)?;
        let (public, _) = vector::tree_key(&tree, SchemeId::Xmss, sub, 0).map_err(derive_err)?;
        Ok(public)
    }

    /// The wallet of `kind` at number `sub` of the account, when it is here.
    pub fn seed_wallet(&self, seed: SeedId, sub: u32, kind: SeedKind) -> Option<WalletId> {
        self.wallets
            .iter()
            .find(|wallet| {
                wallet
                    .source
                    .as_ref()
                    .is_some_and(|source| source.is_at(seed, sub))
                    && wallet.seed_kind() == Some(kind)
            })
            .map(|wallet| wallet.id)
    }

    /// Add the wallet of `kind` at number `sub` of the account, opening the
    /// number when it is not open. `label` names that wallet. A Vector
    /// wallet is of a key: the key of its scheme is added first when it is
    /// not, and the wallet keeps its own copy of it to sign with. So is a
    /// key's own wallet at its typed signer address, of the same key, which
    /// an ML-DSA-44 key always has: it is added with the key, before the
    /// Vector wallet asked for. A Signer and
    /// a Vector · Ed25519 wallet need the Key's wallet: one is added first,
    /// under its default name ([`SeedRecord::default_label`]), when it is not
    /// here. Answers the wallets added, the Key first and the one asked for
    /// last.
    ///
    /// A standalone hot wallet already here at the Key's address is taken
    /// into the account, and answered as if added. Nothing changes when the
    /// call is refused.
    pub fn open_kind(
        &mut self,
        seed: SeedId,
        sub: u32,
        kind: SeedKind,
        label: &str,
    ) -> Result<Vec<WalletId>, RosterError> {
        self.open_kind_as(seed, sub, kind, label, None)
    }

    /// [`Self::open_kind`], with an XMSS wallet coming in fresh only when
    /// `restored` says so: the answer the chain or the person gave
    /// (`vector::xmss_arrival`). With `None` it comes in restored: nothing
    /// said no other copy of its words holds it, words made here included.
    /// Ignored for any other kind.
    pub fn open_kind_as(
        &mut self,
        seed: SeedId,
        sub: u32,
        kind: SeedKind,
        label: &str,
        restored: Option<bool>,
    ) -> Result<Vec<WalletId>, RosterError> {
        if label.trim().is_empty() {
            return Err(RosterError::NoLabel);
        }
        let record = self.seed_record(seed)?;
        if record.secret.is_none() {
            return Err(RosterError::SeedElsewhere(record.label.clone()));
        }
        if let SeedKind::Vector { scheme } = kind {
            let closed = record
                .sub(sub)
                .is_some_and(|open| open.closed.contains(&kind));
            if closed && scheme.is_stateful() {
                return Err(RosterError::Closed(kind.label()));
            }
        }
        // Worked on a copy, so that a refusal half way leaves nothing behind.
        let mut next = self.clone();
        let added = next.open_kind_in(seed, sub, kind, label, restored)?;
        *self = next;
        Ok(added)
    }

    fn open_kind_in(
        &mut self,
        seed: SeedId,
        sub: u32,
        kind: SeedKind,
        label: &str,
        restored: Option<bool>,
    ) -> Result<Vec<WalletId>, RosterError> {
        let schemes: Vec<SchemeId> = match kind {
            SeedKind::Vector { scheme } if scheme != SchemeId::Ed25519 => vec![scheme],
            SeedKind::TypedSigner { scheme } => {
                if typed_scheme(scheme).is_none() {
                    return Err(RosterError::BadKey(
                        TypedSignerError::NoAddress(scheme).to_string(),
                    ));
                }
                vec![scheme]
            }
            SeedKind::Vector { .. } | SeedKind::Key | SeedKind::Signer => Vec::new(),
        };
        self.open_sub_with(seed, sub, &schemes)?;
        let tree = self.seed_of(seed)?;
        let account = self.seed_record(seed)?;
        let key_label = account.default_label(sub, SeedKind::Key);
        let open = account.sub(sub).cloned().ok_or(RosterError::NoSuchSeed)?;
        let source = SeedSource {
            seed,
            sub,
            path: None,
        };

        let mut added = Vec::new();
        let key = match kind {
            SeedKind::Key => Some(label.to_string()),
            SeedKind::Signer
            | SeedKind::Vector {
                scheme: SchemeId::Ed25519,
            } => self
                .seed_wallet(seed, sub, SeedKind::Key)
                .is_none()
                .then_some(key_label),
            SeedKind::Vector { .. } | SeedKind::TypedSigner { .. } => None,
        };
        if let Some(key_label) = key {
            added.push(self.add_seed_key(&tree, &source, open.ed25519, &key_label)?);
        }
        match kind {
            SeedKind::TypedSigner { scheme } => {
                added.push(self.add_typed_signer(&tree, &source, &open, scheme, label)?);
            }
            // The key's own wallet goes with the key, under its default
            // name, whichever of its wallets was asked for.
            SeedKind::Vector { scheme } => added.extend(self.give_typed_signer(seed, sub, scheme)?),
            SeedKind::Key | SeedKind::Signer => {}
        }
        let key_wallet = || {
            self.seed_wallet(seed, sub, SeedKind::Key)
                .ok_or(RosterError::NoSuchSeed)
        };

        let wallet = match kind {
            SeedKind::Key | SeedKind::TypedSigner { .. } => None,
            SeedKind::Signer => Some(WalletRecord::programmatic(
                label,
                open.ed25519,
                Some(key_wallet()?),
            )),
            SeedKind::Vector { scheme } => Some(match scheme {
                SchemeId::Ed25519 => WalletRecord::vector(
                    label,
                    scheme,
                    vector::PROGRAM_ID,
                    open.ed25519.to_bytes().to_vec(),
                    Authority::Wallet {
                        wallet: key_wallet()?,
                    },
                ),
                SchemeId::MlDsa44 | SchemeId::Falcon512 | SchemeId::Xmss | SchemeId::Mayo2 => {
                    let (public, secret) =
                        vector::tree_key(&tree, scheme, sub, 0).map_err(derive_err)?;
                    let mut wallet = WalletRecord::vector(
                        label,
                        scheme,
                        vector::PROGRAM_ID,
                        public,
                        Authority::Held {
                            secret: SecretBytes(secret.to_vec()),
                            next_leaf: 0,
                        },
                    );
                    if scheme == SchemeId::Xmss {
                        let restored = restored.unwrap_or(true);
                        set_phrase(&mut wallet, restored);
                    }
                    wallet
                }
            }),
        };
        if let Some(mut wallet) = wallet {
            wallet.source = Some(source);
            // A wallet that holds its own key names nobody who signs for
            // it, so nobody pays its fees unless one is set: the account's
            // Key does. A Signer and a Vector · Ed25519 wallet are paid for
            // by the key that signs for them.
            if matches!(
                wallet.kind,
                WalletKind::Programmatic {
                    authority: Authority::Held { .. },
                    ..
                }
            ) {
                wallet.kind.set_fee_payer(self.seed_fee_payer(seed, sub));
            }
            let id = wallet.id;
            self.add_contract_wallet(wallet)?;
            added.push(id);
        }

        let kinds: Vec<SeedKind> = added
            .iter()
            .filter_map(|id| {
                self.wallets
                    .iter()
                    .find(|record| record.id == *id)
                    .and_then(WalletRecord::seed_kind)
            })
            .collect();
        let opened = self
            .seed_record_mut(seed)?
            .sub_mut(sub)
            .ok_or(RosterError::NoSuchSeed)?;
        for kind in kinds {
            opened.note_opened(kind);
        }
        Ok(added)
    }

    /// The wallet that pays the fees of a wallet of number `sub` that holds
    /// its own key: that number's Key, or the account's own at number 0,
    /// whichever is here first. `None` when neither is.
    pub(crate) fn seed_fee_payer(&self, seed: SeedId, sub: u32) -> Option<WalletId> {
        [sub, 0].into_iter().find_map(|number| {
            let id = self.seed_wallet(seed, number, SeedKind::Key)?;
            self.wallets
                .iter()
                .find(|wallet| wallet.id == id)?
                .kind
                .can_pay()
                .then_some(id)
        })
    }

    /// Add the Key of number `source.sub`, or take a standalone hot wallet
    /// of the same address into the account.
    fn add_seed_key(
        &mut self,
        tree: &Bip39Seed,
        source: &SeedSource,
        pubkey: Pubkey,
        label: &str,
    ) -> Result<WalletId, RosterError> {
        if let Some(standalone) = self.wallets.iter_mut().find(|wallet| {
            wallet.address() == Some(pubkey)
                && wallet.source.is_none()
                && matches!(
                    wallet.kind,
                    WalletKind::Keypair { .. } | WalletKind::Seed { .. }
                )
        }) {
            standalone.source = Some(source.clone());
            return Ok(standalone.id);
        }
        let (secret, derived) = tree
            .ed25519_at(&sub_account_path(source.sub))
            .map_err(derive_err)?;
        debug_assert_eq!(derived, pubkey);
        let secret = zeroize::Zeroizing::new(secret);
        let mut wallet = WalletRecord::from_keypair_seed(label, *secret);
        wallet.source = Some(source.clone());
        let id = wallet.id;
        self.add_signers(&[NewSigner {
            wallet,
            pubkey,
            label: label.to_string(),
            origin: Origin::Derived,
        }])?;
        Ok(id)
    }

    /// Add the wallet of the key of `scheme` at number `source.sub` itself,
    /// at its typed signer address, or take a standalone one of the same
    /// key into the account. The key is the one the number already has: it
    /// is made from the seed again, for its private half, and must be the
    /// public key kept at the number.
    fn add_typed_signer(
        &mut self,
        tree: &Bip39Seed,
        source: &SeedSource,
        open: &SubAccount,
        scheme: SchemeId,
        label: &str,
    ) -> Result<WalletId, RosterError> {
        let (public, secret) = vector::tree_key(tree, scheme, source.sub, 0).map_err(derive_err)?;
        if open.key(scheme) != Some(public.as_slice()) {
            return Err(RosterError::Derive(format!(
                "The {} key this account makes at this number is not the one kept for it.",
                scheme.label()
            )));
        }
        let mut wallet = WalletRecord::typed_signer(label, scheme, public, &secret)
            .map_err(|err| RosterError::BadKey(err.to_string()))?;
        wallet.source = Some(source.clone());
        let id = wallet.id;
        let pubkey = wallet
            .address()
            .ok_or_else(|| RosterError::BadKey(TypedSignerError::BadKey(scheme).to_string()))?;
        // The same wallet kept when its account was removed comes back
        // into it, with the name it has.
        if let Some(standalone) = self.wallets.iter_mut().find(|known| {
            known.source.is_none()
                && known.address() == Some(pubkey)
                && known.kind.typed_signer().is_some()
        }) {
            standalone.source = Some(source.clone());
            return Ok(standalone.id);
        }
        self.add_signers(&[NewSigner {
            wallet,
            pubkey,
            label: label.to_string(),
            origin: Origin::Derived,
        }])?;
        Ok(id)
    }

    /// Remove the account, and its wallets or not. Keeping them is refused
    /// while an XMSS wallet of the account is here, since its next keys come
    /// from the account's seed.
    pub fn remove_seed(&mut self, seed: SeedId, wallets: SeedWallets) -> Result<(), RosterError> {
        self.seed_record(seed)?;
        let of_seed = |wallet: &WalletRecord| {
            wallet
                .source
                .as_ref()
                .is_some_and(|source| source.seed == seed)
        };
        match wallets {
            SeedWallets::Remove => {
                let ids: Vec<WalletId> = self
                    .wallets
                    .iter()
                    .filter(|wallet| of_seed(wallet))
                    .map(|wallet| wallet.id)
                    .collect();
                for id in ids {
                    self.remove_wallet(id);
                }
            }
            SeedWallets::Keep => {
                if let Some(xmss) = self.wallets.iter().find(|wallet| {
                    of_seed(wallet)
                        && wallet.seed_kind()
                            == Some(SeedKind::Vector {
                                scheme: SchemeId::Xmss,
                            })
                }) {
                    return Err(RosterError::KeepsSeed(xmss.label.clone()));
                }
                for wallet in self.wallets.iter_mut().filter(|wallet| of_seed(wallet)) {
                    wallet.source = None;
                }
            }
        }
        self.seeds.retain(|record| record.id != seed);
        Ok(())
    }

    /// The account, number and kind of a wallet made from an account.
    fn source_kind(&self, wallet: WalletId) -> Option<(SeedSource, SeedKind)> {
        self.wallets
            .iter()
            .find(|record| record.id == wallet)
            .and_then(|record| Some((record.source.clone()?, record.seed_kind()?)))
    }

    /// Whether [`Self::mark_closed`] would note anything: the wallet is of
    /// an account, and its kind is not noted closed at its number yet.
    pub fn closed_unnoted(&self, wallet: WalletId) -> bool {
        self.source_kind(wallet).is_some_and(|(source, kind)| {
            self.seed_record(source.seed)
                .ok()
                .zip(source.number())
                .and_then(|(record, sub)| record.sub(sub))
                .is_some_and(|open| !open.closed.contains(&kind))
        })
    }

    /// Note that the wallet's kind was closed on chain at its number. Does
    /// nothing for a wallet not made from an account.
    pub fn mark_closed(&mut self, wallet: WalletId) {
        let Some((source, kind)) = self.source_kind(wallet) else {
            return;
        };
        if let Some(open) = self
            .seed_record_mut(source.seed)
            .ok()
            .zip(source.number())
            .and_then(|(record, sub)| record.sub_mut(sub))
        {
            if !open.closed.contains(&kind) {
                open.closed.push(kind);
            }
        }
    }

    /// Choose the kind that stands for number `sub` of the account, which
    /// becomes its key's default too. `None` leaves it to the Ed25519 key's
    /// default. See `seed_rows`.
    pub fn set_default(&mut self, seed: SeedId, sub: u32, kind: Option<SeedKind>) {
        if let Some(open) = self
            .seed_record_mut(seed)
            .ok()
            .and_then(|record| record.sub_mut(sub))
        {
            open.choose_default(kind);
        }
    }

    /// The wallet that stands for number `sub` of the account: see
    /// `SubAccount::number_default`.
    pub fn default_wallet(&self, seed: SeedId, sub: u32) -> Option<WalletId> {
        let open = self.seed_record(seed).ok()?.sub(sub)?;
        let kind = open.number_default(&self.kinds_here(seed, sub))?;
        self.seed_wallet(seed, sub, kind)
    }
}

/// Give a Vector XMSS wallet of an account its phrase: no words, since the
/// keys come from the account's seed, and key number 0.
pub(crate) fn set_phrase(wallet: &mut WalletRecord, restored: bool) {
    if let WalletKind::Programmatic {
        protocol: Protocol::Vector { phrase, .. },
        ..
    } = &mut wallet.kind
    {
        *phrase = Some(KeyPhrase {
            words: SecretString(String::new()),
            index: 0,
            restored,
            recovery_spent: Default::default(),
        });
    }
}

#[cfg(test)]
#[path = "seed_ops_tests.rs"]
mod tests;

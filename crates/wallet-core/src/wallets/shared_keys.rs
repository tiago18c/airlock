//! Wallets moved between devices by their public keys alone.
//!
//! The device that holds a key exports what another device needs to act for
//! it: the address of a key, the scheme (its verifier program) and key a
//! Vector account was made from, the authority of a programmatic signer, or a Squads multisig. The
//! other device adds each one without its secret: an address as an offline
//! wallet, a Vector account or a programmatic signer with its key elsewhere
//! (or as the offline wallet of that key, when it has one), and a multisig
//! as the same multisig. A Vector account is initialized from there, since
//! initializing needs a fee payer and a recent blockhash, and the key never
//! signs it.
//!
//! The wallets of one number of an account go together, with the account's
//! label and mark ([`exportable_sub`]), so the other device groups them
//! under the same account, without its seed ([`VaultData::add_seed_keys`]).

use crate::ids::{SeedId, WalletId};
use crate::transport::protocol::{KeyRole, SeedKeys, WalletKey};
use crate::wallets::programmatic::programmatic_signer_address;
use crate::wallets::record::{Authority, WalletClass, WalletKind, WalletRecord};
use crate::wallets::roster::{RosterError, WalletSummary};
use crate::wallets::seeds::{SeedKind, SeedMark, SeedRecord, SeedSource, SubAccount};
use crate::wallets::squads::{Squad, SquadsProgram};
use crate::wallets::vault::VaultData;
use crate::wallets::vector::{self, scheme_offered, SchemeId, PROGRAM_ID};
use solana_pubkey::Pubkey;

/// A wallet of this device that another device can add by its key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exportable {
    pub id: WalletId,
    pub key: WalletKey,
    /// What the other device adds it as.
    pub becomes: String,
}

/// Every wallet of `wallets` that another device can add: a hot, offline or
/// hardware wallet's Ed25519 key (a Seed Vault's included) as an offline
/// wallet there (a typed signer wallet is left out), a Vector wallet of an offered scheme and an Ed25519 programmatic
/// signer with their key elsewhere, and a Squads multisig as itself.
pub fn exportable(wallets: &[WalletSummary]) -> Vec<Exportable> {
    wallets.iter().filter_map(exportable_one).collect()
}

fn exportable_one(wallet: &WalletSummary) -> Option<Exportable> {
    // A typed signer's address is no Ed25519 key, so it is no offline
    // wallet there. It needs no entry of its own: its key goes, with its
    // Vector wallet or as a key with no wallet, and the other device
    // derives the wallet's address from it (`add_seed_keys`), as a build
    // from before reads the same keys and nothing more.
    if wallet.wrong_key || wallet.typed_signer.is_some() {
        return None;
    }
    let (role, key, becomes) = match (&wallet.class, &wallet.contract) {
        (WalletClass::Hot | WalletClass::Offline | WalletClass::Hardware, _) => (
            KeyRole::Address,
            wallet.address?.to_bytes().to_vec(),
            "Offline wallet".to_string(),
        ),
        (WalletClass::SmartContract, Some(kind)) => {
            if let Some(settings) = kind.vector_settings() {
                // A key names a Vector wallet's address only until `Migrate`
                // moves its account: the other device would derive another
                // address from the key it signs with now.
                if !scheme_offered(settings.scheme) || settings.origin.is_some() {
                    return None;
                }
                (
                    KeyRole::Vector {
                        verifier: settings.scheme.verifier().to_bytes(),
                    },
                    settings.key.to_vec(),
                    format!("Vector wallet · {}", settings.scheme.label()),
                )
            } else if let Some(authority) = kind.signer_authority() {
                (
                    KeyRole::Programmatic,
                    authority.to_bytes().to_vec(),
                    "Programmatic signer".to_string(),
                )
            } else if kind.squad_absence().is_some() {
                return None;
            } else if let WalletKind::Squads { vault, .. } = kind {
                let squad = kind.squad()?;
                let index = (0..=u8::MAX).find(|index| squad.vault(*index) == *vault)?;
                (
                    KeyRole::Squads {
                        program: program_byte(squad.program),
                        vault: index,
                    },
                    squad.address.to_bytes().to_vec(),
                    squads_label(squad.program, index),
                )
            } else {
                return None;
            }
        }
        (WalletClass::SmartContract, None) => return None,
    };
    Some(Exportable {
        id: wallet.id,
        key: WalletKey {
            role,
            label: wallet.label.clone(),
            key,
        },
        becomes,
    })
}

/// Why a number of an account has nothing to show another device.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ShareError {
    #[error("That account is not in this vault.")]
    NoSuchSeed,
    #[error("{account} has no sub-account {sub} on this device.")]
    NoSuchSub { account: String, sub: u32 },
    #[error("{0} has no wallet on this device that another device can add.")]
    NothingToShare(String),
}

/// What a device shows for number `sub` of the account `seed`: the
/// account's label and mark, the number, the key of each wallet of the
/// account at that number that is in this vault, as [`exportable`] gives
/// it, and each key added at the number that no wallet among them carries,
/// as a key with no wallet ([`KeyRole::Key`]). Public keys only.
pub fn exportable_sub(vault: &VaultData, seed: SeedId, sub: u32) -> Result<SeedKeys, ShareError> {
    let account = vault
        .seeds
        .iter()
        .find(|record| record.id == seed)
        .ok_or(ShareError::NoSuchSeed)?;
    if account.sub(sub).is_none() {
        return Err(ShareError::NoSuchSub {
            account: account.label.clone(),
            sub,
        });
    }
    let mut keys: Vec<WalletKey> = vault
        .summaries()
        .iter()
        .filter(|wallet| {
            wallet.seed_kind.is_some()
                && wallet
                    .source
                    .as_ref()
                    .is_some_and(|source| source.is_at(seed, sub))
        })
        .filter_map(exportable_one)
        .map(|one| one.key)
        .collect();
    // Each key added at the number goes too, whether or not a wallet of it
    // is here: a key whose Vector wallet went above goes in that wallet's
    // entry, and any other as a key with no wallet. The Ed25519 key goes
    // as one too when no wallet above names it, so the other device can
    // open the number.
    let open = account.sub(sub).expect("checked above");
    let carried = |scheme: SchemeId, keys: &[WalletKey]| {
        keys.iter().any(|key| match key.role {
            KeyRole::Vector { verifier } | KeyRole::Key { verifier } => {
                SchemeId::from_verifier(&Pubkey::new_from_array(verifier)) == Some(scheme)
            }
            KeyRole::Address | KeyRole::Programmatic | KeyRole::Squads { .. } => false,
        })
    };
    let lone: Vec<WalletKey> = open
        .keys
        .iter()
        .filter(|kept| scheme_offered(kept.scheme) && !carried(kept.scheme, &keys))
        .map(|kept| WalletKey {
            role: KeyRole::Key {
                verifier: kept.scheme.verifier().to_bytes(),
            },
            label: format!("{} key", kept.scheme.label()),
            key: kept.key.0.clone(),
        })
        .collect();
    let names_ed25519 = keys.iter().any(|key| {
        matches!(key.role, KeyRole::Address | KeyRole::Programmatic)
            || carried(SchemeId::Ed25519, std::slice::from_ref(key))
    });
    if !lone.is_empty() && !names_ed25519 {
        keys.push(WalletKey {
            role: KeyRole::Key {
                verifier: SchemeId::Ed25519.verifier().to_bytes(),
            },
            label: "Ed25519 key".into(),
            key: open.ed25519.to_bytes().to_vec(),
        });
    }
    keys.extend(lone);
    if keys.is_empty() {
        return Err(ShareError::NothingToShare(sub_name(&account.label, sub)));
    }
    Ok(SeedKeys {
        label: account.label.clone(),
        mark: account.mark.0,
        sub,
        keys,
    })
}

/// Number `sub` of `account` in words: the account itself for 0.
fn sub_name(account: &str, sub: u32) -> String {
    match sub {
        0 => account.to_string(),
        n => format!("Sub-account {n} of {account}"),
    }
}

/// What adding one arriving key would do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Arrival {
    /// It would be a new wallet.
    New,
    /// A wallet here already has its address.
    AlreadyHere { label: String },
    /// It cannot be added, and why.
    Refused(String),
}

/// One key that arrived from another device, as this device reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArrivingKey {
    pub key: WalletKey,
    /// Where its funds are. `None` when the key cannot be read.
    pub address: Option<Pubkey>,
    /// What it is added as.
    pub becomes: String,
    pub arrival: Arrival,
}

/// Read `keys` against the wallets already here. The same address twice in
/// `keys` is new once and then already here.
pub fn arriving(wallets: &[WalletSummary], keys: &[WalletKey]) -> Vec<ArrivingKey> {
    let mut seen: Vec<(Pubkey, String)> = wallets
        .iter()
        .filter_map(|wallet| Some((wallet.address?, wallet.label.clone())))
        .collect();
    keys.iter()
        .map(|key| {
            let read = read_key(key);
            let (address, becomes, arrival) = match read {
                Err((becomes, why)) => (None, becomes, Arrival::Refused(why)),
                Ok((address, becomes)) => {
                    let arrival = match seen.iter().find(|(known, _)| *known == address) {
                        Some((_, label)) => Arrival::AlreadyHere {
                            label: label.clone(),
                        },
                        None => {
                            seen.push((address, key.label.clone()));
                            Arrival::New
                        }
                    };
                    (Some(address), becomes, arrival)
                }
            };
            ArrivingKey {
                key: key.clone(),
                address,
                becomes,
                arrival,
            }
        })
        .collect()
}

fn program_byte(program: SquadsProgram) -> u8 {
    match program {
        SquadsProgram::V4 => 0,
        SquadsProgram::SmartAccount => 1,
    }
}

fn program_from_byte(byte: u8) -> Option<SquadsProgram> {
    match byte {
        0 => Some(SquadsProgram::V4),
        1 => Some(SquadsProgram::SmartAccount),
        _ => None,
    }
}

/// What a multisig spending from vault number `vault` is added as.
fn squads_label(program: SquadsProgram, vault: u8) -> String {
    let name = match program {
        SquadsProgram::V4 => "Squads v4",
        SquadsProgram::SmartAccount => "Squads smart account",
    };
    if vault == 0 {
        name.to_string()
    } else {
        format!("{name} · vault {vault}")
    }
}

/// The address `key` holds, or why it holds none.
fn address_of(key: &WalletKey, becomes: &str) -> Result<Pubkey, (String, String)> {
    let bytes: [u8; 32] = key
        .key
        .as_slice()
        .try_into()
        .map_err(|_| (becomes.to_string(), "An address is 32 bytes.".to_string()))?;
    Ok(Pubkey::new_from_array(bytes))
}

/// The multisig `key` names, the number of the vault it spends from, and
/// what it is added as.
fn squad_of(key: &WalletKey) -> Result<(Squad, u8, String), (String, String)> {
    let KeyRole::Squads { program, vault } = key.role else {
        return Err(("Squads multisig".into(), "Not a multisig.".into()));
    };
    let Some(program) = program_from_byte(program) else {
        return Err((
            "Squads multisig".into(),
            format!("Squads program {program} is not one this build knows."),
        ));
    };
    let becomes = squads_label(program, vault);
    let address = address_of(key, &becomes)?;
    Ok((Squad { program, address }, vault, becomes))
}

/// The address `key` stands for and what it is added as, or what it would
/// have been and why it cannot be.
fn read_key(key: &WalletKey) -> Result<(Pubkey, String), (String, String)> {
    match key.role {
        KeyRole::Address => Ok((address_of(key, "Offline wallet")?, "Offline wallet".into())),
        KeyRole::Programmatic => {
            let authority = address_of(key, "Programmatic signer")?;
            Ok((
                programmatic_signer_address(&authority),
                "Programmatic signer".into(),
            ))
        }
        KeyRole::Squads { .. } => {
            let (squad, vault, becomes) = squad_of(key)?;
            Ok((squad.vault(vault), becomes))
        }
        KeyRole::Key { verifier } => {
            let becomes = match SchemeId::from_verifier(&Pubkey::new_from_array(verifier)) {
                Some(scheme) => format!("{} key", scheme.label()),
                None => "Key".into(),
            };
            Err((
                becomes,
                "A key with no wallet arrives only with the other keys of its account.".into(),
            ))
        }
        KeyRole::Vector { verifier } => {
            let verifier = Pubkey::new_from_array(verifier);
            let Some(scheme) = SchemeId::from_verifier(&verifier) else {
                return Err((
                    "Vector wallet".into(),
                    format!(
                        "Its scheme's verifier program, {verifier}, is not one this build knows."
                    ),
                ));
            };
            let becomes = format!("Vector wallet · {}", scheme.label());
            if !scheme_offered(scheme) {
                return Err((
                    becomes,
                    format!("{} wallets are not offered.", scheme.label()),
                ));
            }
            vector::wallet_address(&PROGRAM_ID, scheme, &key.key)
                .map(|address| (address, becomes.clone()))
                .map_err(|err| (becomes, err.to_string()))
        }
    }
}

/// One arriving key to add, under the label the user gave it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyToAdd {
    pub key: WalletKey,
    pub label: String,
}

/// A wallet [`VaultData::add_wallet_keys`] stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddedKey {
    pub id: WalletId,
    pub address: Pubkey,
    pub label: String,
    /// An offline wallet, rather than a Vector wallet, a programmatic
    /// signer or a multisig.
    pub offline: bool,
}

impl VaultData {
    /// Add every key of `keys`, each paid for by `fee_payer`. Addresses go
    /// in first, so a Vector account or a programmatic signer of an Ed25519
    /// key added with it signs as that offline wallet. A multisig is added
    /// without its members, which the chain has. One that cannot be added
    /// refuses them all.
    pub fn add_wallet_keys(
        &mut self,
        keys: &[KeyToAdd],
        fee_payer: Option<WalletId>,
    ) -> Result<Vec<AddedKey>, RosterError> {
        let mut added = Vec::with_capacity(keys.len());
        let (addresses, accounts): (Vec<&KeyToAdd>, Vec<&KeyToAdd>) = keys
            .iter()
            .partition(|entry| entry.key.role == KeyRole::Address);
        for entry in addresses.into_iter().chain(accounts) {
            let label = entry.label.trim().to_string();
            if label.is_empty() {
                return Err(RosterError::NoLabel);
            }
            let (address, _) = read_key(&entry.key).map_err(|(_, why)| RosterError::BadKey(why))?;
            let id = match entry.key.role {
                KeyRole::Address => self.add_offline_wallet(label.clone(), address, fee_payer)?,
                KeyRole::Vector { verifier } => {
                    let scheme = SchemeId::from_verifier(&Pubkey::new_from_array(verifier))
                        .expect("read above");
                    let authority = self.authority_for(scheme, &entry.key.key);
                    let mut wallet = WalletRecord::vector(
                        label.clone(),
                        scheme,
                        PROGRAM_ID,
                        entry.key.key.clone(),
                        authority,
                    );
                    wallet.kind.set_fee_payer(fee_payer);
                    let id = wallet.id;
                    self.add_contract_wallet(wallet)?;
                    id
                }
                KeyRole::Programmatic => {
                    let authority_wallet =
                        match self.authority_for(SchemeId::Ed25519, &entry.key.key) {
                            Authority::Wallet { wallet } => Some(wallet),
                            _ => None,
                        };
                    let authority = Pubkey::new_from_array(
                        entry.key.key.as_slice().try_into().expect("read above"),
                    );
                    let mut wallet =
                        WalletRecord::programmatic(label.clone(), authority, authority_wallet);
                    wallet.kind.set_fee_payer(fee_payer);
                    let id = wallet.id;
                    self.add_contract_wallet(wallet)?;
                    id
                }
                KeyRole::Key { .. } => {
                    return Err(RosterError::BadKey(
                        "A key with no wallet arrives only with the other keys of its account."
                            .into(),
                    ))
                }
                KeyRole::Squads { .. } => {
                    let (squad, vault, _) =
                        squad_of(&entry.key).map_err(|(_, why)| RosterError::BadKey(why))?;
                    let mut wallet = WalletRecord::squads(label.clone(), squad, Vec::new(), 0);
                    if let WalletKind::Squads { vault: spends, .. } = &mut wallet.kind {
                        *spends = squad.vault(vault);
                    }
                    wallet.kind.set_fee_payer(fee_payer);
                    let id = wallet.id;
                    self.add_contract_wallet(wallet)?;
                    id
                }
            };
            added.push(AddedKey {
                id,
                address,
                label,
                offline: entry.key.role == KeyRole::Address,
            });
        }
        Ok(added)
    }

    /// Add the keys of one number of an account that arrived from another
    /// device, `labels[i]` naming the wallet of `keys.keys[i]`, each new one
    /// paid for by `fee_payer`. Answers the wallet of each key, in the order
    /// they arrived.
    ///
    /// The account is the one here with the same mark, or a new one with
    /// the label that arrived and no seed. The number is opened from the
    /// Ed25519 key among what arrived (the Key's address, the Signer's
    /// authority, a Vector · Ed25519 wallet's key, or the Ed25519 key with
    /// no wallet); a number not open here
    /// with none of those among its keys is refused. Each key is then:
    ///
    /// - the wallet of its kind already here at that number, answered as it
    ///   is, so keys that arrive twice change nothing;
    /// - a standalone wallet already here at its address, of the same kind,
    ///   taken into the account;
    /// - on a device that holds the account's seed, the wallet made from the
    ///   seed as [`VaultData::open_kind`] makes it, an XMSS one restored,
    ///   since another device has its key;
    /// - otherwise, a wallet added as [`VaultData::add_wallet_keys`] adds
    ///   one, with its key elsewhere.
    ///
    /// Each is checked to be at the address that arrived. A key that arrived
    /// with no wallet ([`KeyRole::Key`]), and the key of each Vector wallet,
    /// is added as a key of the number: made from the seed where this
    /// device holds it (an ML-DSA-44 key with its own wallet, as
    /// [`VaultData::add_key`] adds it), and kept as it arrived otherwise,
    /// checked against one kept already. A key with no wallet makes no wallet, so nothing is
    /// answered for it, and its label is not read. An ML-DSA-44 key, with
    /// its Vector wallet or alone, also gives the wallet at its own typed
    /// signer address (SIMD-0759): made with its key where the seed is
    /// here, and with its key elsewhere otherwise, at the address this
    /// device derives from the key. That wallet is not answered either. One that cannot be added
    /// refuses them all, and nothing changes.
    pub fn add_seed_keys(
        &mut self,
        keys: &SeedKeys,
        labels: &[String],
        fee_payer: Option<WalletId>,
    ) -> Result<Vec<WalletId>, RosterError> {
        if labels.len() != keys.keys.len() {
            return Err(RosterError::BadKey(
                "Each key that arrived needs its own label.".into(),
            ));
        }
        let mut arrived = Vec::with_capacity(keys.keys.len());
        let mut lone: Vec<(SchemeId, Vec<u8>)> = Vec::new();
        let mut ed25519 = None;
        for (at, (key, label)) in keys.keys.iter().zip(labels).enumerate() {
            if let Some(scheme) = lone_key_of(key) {
                let scheme = scheme?;
                if lone.iter().any(|(known, _)| *known == scheme) {
                    return Err(RosterError::BadKey(format!(
                        "The {} key arrived twice for one sub-account.",
                        scheme.label()
                    )));
                }
                if scheme == SchemeId::Ed25519 {
                    ed25519 = Pubkey::try_from(key.key.as_slice()).ok();
                } else {
                    lone.push((scheme, key.key.clone()));
                }
                continue;
            }
            let one = read_seed_key(at, key, label)?;
            if arrived.iter().any(|known: &SeedKey| known.kind == one.kind) {
                return Err(RosterError::BadKey(format!(
                    "{} arrived twice for one sub-account.",
                    one.kind.label()
                )));
            }
            arrived.push(one);
        }
        if arrived.is_empty() && lone.is_empty() {
            return Err(RosterError::BadKey(
                "No key arrived for this account.".into(),
            ));
        }
        // The Key first, so what it controls signs as its wallet.
        arrived.sort_by_key(|one| one.kind != SeedKind::Key);
        for one in &arrived {
            match (ed25519, one.ed25519) {
                (Some(known), Some(key)) if known != key => {
                    return Err(RosterError::BadKey(
                        "These keys are not all of one sub-account.".into(),
                    ))
                }
                (None, key) => ed25519 = key,
                (Some(_), _) => {}
            }
        }

        // Worked on a copy, so that a refusal half way leaves nothing behind.
        let mut next = self.clone();
        let added = next.add_seed_keys_in(keys, &arrived, &lone, ed25519, fee_payer)?;
        *self = next;
        Ok(added)
    }

    fn add_seed_keys_in(
        &mut self,
        keys: &SeedKeys,
        arrived: &[SeedKey],
        lone: &[(SchemeId, Vec<u8>)],
        ed25519: Option<Pubkey>,
        fee_payer: Option<WalletId>,
    ) -> Result<Vec<WalletId>, RosterError> {
        let sub = keys.sub;
        let seed = self.seed_by_mark(keys);
        let account = self.account(seed);
        let account_label = account.label.clone();
        let holds_seed = account.secret.is_some();
        if holds_seed {
            self.open_sub(seed, sub)?;
        }
        match (self.account(seed).sub(sub), ed25519) {
            (Some(open), Some(key)) if open.ed25519 != key => {
                return Err(RosterError::BadKey(format!(
                    "These keys are not those of {} on this device.",
                    sub_name(&account_label, sub)
                )))
            }
            (Some(_), _) => {}
            (None, Some(key)) => self
                .account_mut(seed)
                .insert_sub(SubAccount::from_key(sub, key)),
            (None, None) => {
                return Err(RosterError::BadKey(format!(
                    "{} is not on this device yet, and its Key did not arrive with these keys. Add its Key first.",
                    sub_name(&account_label, sub)
                )))
            }
        }
        // The keys that arrived: each a key of the number here, whether or
        // not a wallet of it came too.
        let schemes = arrived
            .iter()
            .filter_map(|one| match one.kind {
                SeedKind::Vector { scheme } => Some((scheme, one.key.key.clone())),
                SeedKind::Key | SeedKind::Signer | SeedKind::TypedSigner { .. } => None,
            })
            .chain(lone.iter().cloned())
            .filter(|(scheme, _)| *scheme != SchemeId::Ed25519);
        for (scheme, key) in schemes.collect::<Vec<_>>() {
            if holds_seed {
                // Made from the seed here, and checked to be the same.
                self.add_key(seed, sub, scheme)?;
            }
            let open = self.account_mut(seed).sub_mut(sub).expect("opened above");
            match open.key(scheme) {
                Some(kept) if kept != key.as_slice() => {
                    return Err(RosterError::BadKey(format!(
                        "The {} key that arrived is not the one {} has here.",
                        scheme.label(),
                        sub_name(&account_label, sub)
                    )))
                }
                Some(_) => {}
                None => open.keep_key(scheme, key),
            }
        }

        let source = SeedSource {
            seed,
            sub,
            path: None,
        };
        let mut answered = vec![None; arrived.len()];
        for one in arrived {
            let id = if let Some(id) = self.seed_wallet(seed, sub, one.kind) {
                id
            } else if let Some(id) = self.take_in(&source, one.kind, one.address) {
                id
            } else if holds_seed {
                // Noted first, so an XMSS wallet comes in restored: another
                // device has its key, and may have signed with it.
                self.account_mut(seed)
                    .sub_mut(sub)
                    .expect("opened above")
                    .note_opened(one.kind);
                self.open_kind(seed, sub, one.kind, &one.label)?;
                let id = self
                    .seed_wallet(seed, sub, one.kind)
                    .ok_or(RosterError::NoSuchSeed)?;
                // With none chosen, it keeps the one the account gave it.
                if fee_payer.is_some() {
                    if let Some(wallet) = self.wallets.iter_mut().find(|wallet| wallet.id == id) {
                        wallet.kind.set_fee_payer(fee_payer);
                    }
                }
                id
            } else {
                let added = self.add_wallet_keys(
                    &[KeyToAdd {
                        key: one.key.clone(),
                        label: one.label.clone(),
                    }],
                    fee_payer,
                )?;
                let id = added
                    .first()
                    .map(|added| added.id)
                    .ok_or(RosterError::NoSuchSeed)?;
                if let Some(wallet) = self.wallets.iter_mut().find(|wallet| wallet.id == id) {
                    wallet.source = Some(source.clone());
                }
                id
            };
            let here = self
                .wallets
                .iter()
                .find(|wallet| wallet.id == id)
                .and_then(WalletRecord::address);
            if here != Some(one.address) {
                return Err(RosterError::BadKey(format!(
                    "{} of {} is at another address on this device than the one that arrived.",
                    one.kind.label(),
                    sub_name(&account_label, sub)
                )));
            }
            self.account_mut(seed)
                .sub_mut(sub)
                .expect("opened above")
                .note_opened(one.kind);
            answered[one.at] = Some(id);
        }
        // An ML-DSA-44 key is a wallet of its own too, at the address it
        // signs for. Where the seed is here, `add_key` above made it with
        // its key. Anywhere else it is added with its key elsewhere, its
        // address derived here from the key that arrived: nothing carries
        // an address or a bump for it, and none would be taken. No key that
        // arrived answers for it, as for one made from the seed.
        if !holds_seed {
            self.give_typed_signers_elsewhere(seed, sub)?;
        }
        Ok(answered.into_iter().flatten().collect())
    }

    /// The account named by the mark of `keys`, made with no seed and the
    /// label that arrived when it is not here.
    fn seed_by_mark(&mut self, keys: &SeedKeys) -> SeedId {
        let mark = SeedMark(keys.mark);
        if let Some(known) = self.seeds.iter().find(|record| record.mark == mark) {
            return known.id;
        }
        let label = match keys.label.trim() {
            "" => "Account".to_string(),
            label => label.to_string(),
        };
        let record = SeedRecord {
            id: SeedId::new(),
            label,
            mark,
            secret: None,
            made_here: false,
            subs: Vec::new(),
        };
        let id = record.id;
        self.seeds.push(record);
        id
    }

    fn account(&self, seed: SeedId) -> &SeedRecord {
        self.seeds
            .iter()
            .find(|record| record.id == seed)
            .expect("found or made by its mark")
    }

    fn account_mut(&mut self, seed: SeedId) -> &mut SeedRecord {
        self.seeds
            .iter_mut()
            .find(|record| record.id == seed)
            .expect("found or made by its mark")
    }

    /// Take a standalone wallet at `address` into the account, when it is
    /// of `kind`.
    fn take_in(
        &mut self,
        source: &SeedSource,
        kind: SeedKind,
        address: Pubkey,
    ) -> Option<WalletId> {
        let wallet = self.wallets.iter_mut().find(|wallet| {
            wallet.source.is_none() && wallet.address() == Some(address) && !wallet.kind.wrong_key()
        })?;
        wallet.source = Some(source.clone());
        if wallet.seed_kind() == Some(kind) {
            Some(wallet.id)
        } else {
            wallet.source = None;
            None
        }
    }

    /// Who signs for a Vector account of `key`: an Ed25519 key that is a
    /// wallet here signs as that wallet, and any other key is elsewhere.
    fn authority_for(&self, scheme: SchemeId, key: &[u8]) -> Authority {
        if scheme != SchemeId::Ed25519 {
            return Authority::Outside;
        }
        self.wallets
            .iter()
            .find(|wallet| {
                matches!(
                    wallet.kind,
                    WalletKind::Keypair { .. }
                        | WalletKind::Seed { .. }
                        | WalletKind::Offline { .. }
                ) && !wallet.kind.wrong_key()
                    && wallet.address().map(|address| address.to_bytes().to_vec())
                        == Some(key.to_vec())
            })
            .map(|wallet| Authority::Wallet { wallet: wallet.id })
            .unwrap_or(Authority::Outside)
    }
}

/// One key of a [`SeedKeys`], read.
struct SeedKey {
    /// Where it was among the keys that arrived.
    at: usize,
    kind: SeedKind,
    key: WalletKey,
    label: String,
    /// The address of its wallet.
    address: Pubkey,
    /// The sub-account's Ed25519 key, when this key gives it.
    ed25519: Option<Pubkey>,
}

/// The kind of wallet of an account that `key` is, as
/// [`VaultData::add_seed_keys`] reads it, or why no account has it.
pub fn seed_kind_of(key: &WalletKey) -> Result<SeedKind, RosterError> {
    match key.role {
        KeyRole::Address => Ok(SeedKind::Key),
        KeyRole::Programmatic => Ok(SeedKind::Signer),
        KeyRole::Vector { verifier } => {
            let verifier = Pubkey::new_from_array(verifier);
            let Some(scheme) = SchemeId::from_verifier(&verifier) else {
                return Err(RosterError::BadKey(format!(
                    "Its scheme's verifier program, {verifier}, is not one this build knows."
                )));
            };
            Ok(SeedKind::Vector { scheme })
        }
        KeyRole::Squads { .. } => Err(RosterError::BadKey(
            "A multisig is not a wallet of an account.".into(),
        )),
        KeyRole::Key { .. } => Err(RosterError::BadKey(
            "A key with no wallet is not a wallet of an account.".into(),
        )),
    }
}

/// The scheme of a key of an account with no wallet ([`KeyRole::Key`]),
/// checked: `None` for a key of any other role, which is a wallet.
pub fn lone_key_of(key: &WalletKey) -> Option<Result<SchemeId, RosterError>> {
    let KeyRole::Key { verifier } = key.role else {
        return None;
    };
    let verifier = Pubkey::new_from_array(verifier);
    let Some(scheme) = SchemeId::from_verifier(&verifier) else {
        return Some(Err(RosterError::BadKey(format!(
            "Its scheme's verifier program, {verifier}, is not one this build knows."
        ))));
    };
    Some(if key.key.len() == scheme.key_len() {
        Ok(scheme)
    } else {
        Err(RosterError::BadKey(format!(
            "A {} key is {} bytes, and this one is {}.",
            scheme.label(),
            scheme.key_len(),
            key.key.len()
        )))
    })
}

/// Read one key of an account's number, refusing what the single-key path
/// refuses and what no account has.
fn read_seed_key(at: usize, key: &WalletKey, label: &str) -> Result<SeedKey, RosterError> {
    let label = label.trim();
    if label.is_empty() {
        return Err(RosterError::NoLabel);
    }
    let (address, _) = read_key(key).map_err(|(_, why)| RosterError::BadKey(why))?;
    let kind = seed_kind_of(key)?;
    let as_address = || Pubkey::try_from(key.key.as_slice()).ok();
    let ed25519 = match kind {
        SeedKind::Key => Some(address),
        SeedKind::Signer => as_address(),
        SeedKind::Vector { scheme } => match scheme {
            SchemeId::Ed25519 => as_address(),
            SchemeId::MlDsa44 | SchemeId::Falcon512 | SchemeId::Xmss | SchemeId::Mayo2 => None,
        },
        // No key that arrives is one: the wallet is derived from the
        // ML-DSA-44 key that arrives (see `exportable_one`).
        SeedKind::TypedSigner { .. } => None,
    };
    Ok(SeedKey {
        at,
        kind,
        key: key.clone(),
        label: label.to_string(),
        address,
        ed25519,
    })
}

#[cfg(test)]
#[path = "shared_keys_tests.rs"]
mod tests;

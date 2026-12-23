//! Accounts: a recovery phrase kept once in the vault, that wallets of every
//! kind are made from without typing it again.
//!
//! An account is the 64-byte BIP-39 seed its words and passphrase make, and
//! what was made from it. The words are not kept. The code says *seed* where
//! the app says *account*, since *account* already means an account on chain.
//!
//! An account has numbered keys: under number `n`, an Ed25519 key, there
//! from the start, and a key of each post-quantum scheme the person added.
//! A Falcon-512, XMSS or MAYO-2 key is not a wallet: the chain has no
//! address for it, and a Vector wallet is an account that key controls. An
//! ML-DSA-44 key has an address of its own under a proposal (SIMD-0759):
//! it is added with its wallet there (`SeedKind::TypedSigner`), and the two
//! are one thing to a person, named by that address. Number 0 is the
//! account itself, and sub-accounts are numbers 1 and up, made from the same
//! seed. Each has a [`SubAccount`], `subs[0]` being the account's own.
//!
//! A wallet made from an account is an ordinary [`WalletRecord`] that keeps
//! the key it signs with, as any wallet does, and names where it came from in
//! its `source`. Signing never reads an account: the seed is read only to add
//! a wallet, to move an XMSS wallet to its next key, and to make public keys.
//!
//! These are the shapes the vault stores, with small helpers. The rules of
//! adding an account and its wallets are in `seed_ops`.
//!
//! [`WalletRecord`]: crate::wallets::record::WalletRecord

use crate::error::DeriveError;
use crate::ids::{hex_bytes, SeedId};
use crate::keys::derive::{sub_account_of, sub_account_path, Bip39Seed};
use crate::wallets::record::PublicBytes;
use crate::wallets::vector::SchemeId;
use serde::{Deserialize, Serialize};
use solana_pubkey::Pubkey;
use wallet_vault::SecretBytes;

/// One recovery phrase with its passphrase, kept once.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeedRecord {
    pub id: SeedId,
    pub label: String,
    /// Names the account, and finds it again when its words are typed in
    /// again. Public.
    pub mark: SeedMark,
    /// The 64-byte BIP-39 seed. `None` when it is on another device and the
    /// account only groups the wallets of its keys that this one has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<SecretBytes>,
    /// The words were made on this device, not typed in.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub made_here: bool,
    /// The numbers open here, in order: number 0, the account itself, and
    /// then the sub-accounts. An account that holds its seed always has
    /// number 0. One whose seed is on another device has the numbers whose
    /// keys arrived, which may not include 0.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subs: Vec<SubAccount>,
}

impl SeedRecord {
    /// The same account with no seed in it, for the list kept outside the
    /// vault.
    pub fn without_secret(&self) -> SeedRecord {
        // Every field is named, with no `..`: a field added here has to be
        // sorted into secret or not before this builds.
        let SeedRecord {
            id,
            label,
            mark,
            secret: _,
            made_here,
            subs,
        } = self;
        SeedRecord {
            id: *id,
            label: label.clone(),
            mark: *mark,
            secret: None,
            made_here: *made_here,
            subs: subs.clone(),
        }
    }

    /// A new account for `seed`, with number 0 and its Ed25519 key, holding
    /// the seed. Nothing else is made: see `VaultData::open_sub`.
    pub fn new(label: &str, seed: &Bip39Seed, made_here: bool) -> Result<SeedRecord, DeriveError> {
        Ok(SeedRecord {
            id: SeedId::new(),
            label: label.trim().to_string(),
            mark: SeedMark(seed.mark()),
            secret: Some(SecretBytes(seed.as_bytes().to_vec())),
            made_here,
            subs: vec![SubAccount::new(seed, 0)?],
        })
    }

    /// The seed this account keeps, when this device has it.
    pub fn seed(&self) -> Option<Result<Bip39Seed, DeriveError>> {
        self.secret
            .as_ref()
            .map(|secret| Bip39Seed::from_bytes(&secret.0))
    }

    /// Number `index`, when it is open.
    pub fn sub(&self, index: u32) -> Option<&SubAccount> {
        self.subs.iter().find(|sub| sub.index == index)
    }

    pub fn sub_mut(&mut self, index: u32) -> Option<&mut SubAccount> {
        self.subs.iter_mut().find(|sub| sub.index == index)
    }

    /// Put `sub` in its place by number, replacing one of the same number.
    pub fn insert_sub(&mut self, sub: SubAccount) {
        match self
            .subs
            .binary_search_by_key(&sub.index, |known| known.index)
        {
            Ok(at) => self.subs[at] = sub,
            Err(at) => self.subs.insert(at, sub),
        }
    }
}

impl SubAccount {
    /// Number `index` of `seed`, with its Ed25519 key and nothing added yet.
    pub fn new(seed: &Bip39Seed, index: u32) -> Result<SubAccount, DeriveError> {
        let (_, ed25519) = seed.ed25519_at(&sub_account_path(index))?;
        Ok(SubAccount {
            index,
            label: None,
            ed25519,
            keys: Vec::new(),
            opened: Vec::new(),
            closed: Vec::new(),
            default: None,
            key_defaults: Vec::new(),
        })
    }

    /// Number `index` of an account whose seed is on another device, from
    /// its Ed25519 key as it arrived, with nothing added yet.
    pub fn from_key(index: u32, ed25519: Pubkey) -> SubAccount {
        SubAccount {
            index,
            label: None,
            ed25519,
            keys: Vec::new(),
            opened: Vec::new(),
            closed: Vec::new(),
            default: None,
            key_defaults: Vec::new(),
        }
    }

    /// The public key of `scheme` added at this number, when it is. The
    /// Ed25519 key is [`SubAccount::ed25519`], and is not read here.
    pub fn key(&self, scheme: SchemeId) -> Option<&[u8]> {
        self.keys
            .iter()
            .find(|known| known.scheme == scheme)
            .map(|known| known.key.0.as_slice())
    }

    /// Keep `key` as the public key of `scheme`, replacing one kept before.
    pub fn keep_key(&mut self, scheme: SchemeId, key: Vec<u8>) {
        match self.keys.iter_mut().find(|known| known.scheme == scheme) {
            Some(known) => known.key = PublicBytes(key),
            None => self.keys.push(SchemeKey {
                scheme,
                key: PublicBytes(key),
            }),
        }
    }

    /// Forget the public key of `scheme`. Answers whether one was kept.
    pub fn drop_key(&mut self, scheme: SchemeId) -> bool {
        let before = self.keys.len();
        self.keys.retain(|known| known.scheme != scheme);
        self.keys.len() != before
    }

    /// Note that `kind` was added here. `opened` never shrinks.
    pub fn note_opened(&mut self, kind: SeedKind) {
        if !self.opened.contains(&kind) {
            self.opened.push(kind);
        }
    }
}

impl SeedKind {
    /// The kind's name, as a sentence or a wallet's name says it:
    /// "Ed25519", "Programmatic signer", "Vector · XMSS", "ML-DSA-44". A
    /// key's own wallet is named by its key's scheme, as every key of a
    /// number is.
    pub fn label(&self) -> String {
        match self {
            SeedKind::Key => SchemeId::Ed25519.label().into(),
            SeedKind::Signer => "Programmatic signer".into(),
            SeedKind::Vector { scheme } => format!("Vector · {}", scheme.label()),
            SeedKind::TypedSigner { scheme } => scheme.label().into(),
        }
    }

    /// The kind's name where a few words name it, as a chip or a menu's
    /// item (D32): the scheme of its key, after what it is where it is not
    /// the key's own wallet. "Ed25519", "EPS · Ed25519" for the programmatic
    /// signer (D28), which may one day answer to a key of another scheme,
    /// "Vector · XMSS".
    pub fn chip(&self) -> String {
        match self {
            SeedKind::Signer => format!("EPS · {}", self.key_scheme().label()),
            SeedKind::Key | SeedKind::Vector { .. } | SeedKind::TypedSigner { .. } => self.label(),
        }
    }

    /// The scheme of the key whose wallet this is: Ed25519 for the Key's own
    /// wallet, its programmatic signer and its Vector wallet.
    pub fn key_scheme(&self) -> SchemeId {
        match self {
            SeedKind::Key | SeedKind::Signer => SchemeId::Ed25519,
            SeedKind::Vector { scheme } | SeedKind::TypedSigner { scheme } => *scheme,
        }
    }
}

/// 16 bytes that name an account's seed, as hex in JSON. No secret: it says
/// nothing of the seed but whether another is the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SeedMark(#[serde(with = "hex_bytes")] pub [u8; 16]);

/// The keys under one number of an account: 0 for the account itself, 1 and
/// up for its sub-accounts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubAccount {
    pub index: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The Ed25519 key at `m/44'/501'/index'/0'`.
    pub ed25519: Pubkey,
    /// The post-quantum keys added at this number, each by its public key:
    /// made once, when the key was added (or its Vector wallet was, or it
    /// arrived from another device), so nothing derives them again to list
    /// them. A key is not a wallet: it has no address the chain knows yet,
    /// but for an ML-DSA-44 key, which a device that holds the account's
    /// seed keeps with its wallet (`VaultData::give_typed_signers`).
    /// Read under its earlier name too, from a vault this work wrote before
    /// keys were added one by one.
    #[serde(default, alias = "vectorKeys", skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<SchemeKey>,
    /// The kinds ever added here on this device. It never shrinks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opened: Vec<SeedKind>,
    /// The kinds closed on chain from this device.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub closed: Vec<SeedKind>,
    /// The kind that acts, and whose address is given, when this number is
    /// chosen. `None`, or a kind not added, is the default of its Ed25519
    /// key's wallets: see `seed_rows`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<SeedKind>,
    /// For a key with more than one wallet, the one chosen to stand for it,
    /// at most one per key ([`SeedKind::key_scheme`]). Today only the
    /// Ed25519 key has more than one: its own, its programmatic signer and
    /// its Vector wallet. A key with none chosen, or whose choice is not
    /// added, is stood for by its own wallet: see `seed_rows`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub key_defaults: Vec<SeedKind>,
}

/// A public key of one scheme.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemeKey {
    pub scheme: SchemeId,
    pub key: PublicBytes,
}

/// A wallet an account, or one of its sub-accounts, can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SeedKind {
    /// Its Ed25519 key.
    Key,
    /// That key's programmatic signer.
    Signer,
    /// A Vector wallet of one scheme.
    Vector { scheme: SchemeId },
    /// The wallet of a post-quantum key itself, at its typed signer address
    /// (SIMD-0759). Only ML-DSA-44 has one, and it is there whenever the
    /// key is, on a device that holds the account's seed.
    TypedSigner { scheme: SchemeId },
}

/// Where a wallet made from an account came from: which account, and which
/// number under it, or none (see [`SeedSource::number`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeedSource {
    pub seed: SeedId,
    /// 0 for the account's own keys, and for a wallet of no number. Read it
    /// through [`SeedSource::number`].
    pub sub: u32,
    /// The Ed25519 path, when it is not `m/44'/501'/sub'/0'`. A wallet with
    /// one is listed under its account, and is not the Key of any number:
    /// see `WalletRecord::seed_kind`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

impl SeedSource {
    /// A wallet of the account `seed` at `path`, a path of the person's own
    /// that no number has (D23).
    pub fn other_path(seed: SeedId, path: String) -> SeedSource {
        SeedSource {
            seed,
            sub: 0,
            path: Some(path),
        }
    }

    /// The number the wallet is of. `None` for a wallet at a path that is
    /// none of the presets `sub_account_of` reads: it is of its account and
    /// of none of its numbers, so it is never a number's, never exported
    /// with a number's keys and never a number's default. The one place the
    /// rule is written.
    pub fn number(&self) -> Option<u32> {
        match &self.path {
            Some(path) => sub_account_of(path).map(|_| self.sub),
            None => Some(self.sub),
        }
    }

    /// Whether the wallet is of number `sub` of the account `seed`.
    pub fn is_at(&self, seed: SeedId, sub: u32) -> bool {
        self.seed == seed && self.number() == Some(sub)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn record() -> SeedRecord {
        SeedRecord {
            id: SeedId([0x11; 16]),
            label: "Treasury".into(),
            mark: SeedMark([0xa1; 16]),
            secret: Some(SecretBytes(vec![0x5e; 64])),
            made_here: true,
            subs: vec![
                SubAccount {
                    index: 0,
                    label: None,
                    ed25519: Pubkey::new_from_array([3; 32]),
                    keys: vec![SchemeKey {
                        scheme: SchemeId::Falcon512,
                        key: PublicBytes(vec![1, 2, 3]),
                    }],
                    opened: vec![
                        SeedKind::Key,
                        SeedKind::Signer,
                        SeedKind::Vector {
                            scheme: SchemeId::Xmss,
                        },
                    ],
                    closed: vec![SeedKind::Vector {
                        scheme: SchemeId::MlDsa44,
                    }],
                    default: Some(SeedKind::Signer),
                    key_defaults: vec![SeedKind::Signer],
                },
                SubAccount {
                    index: 1,
                    label: Some("Payroll".into()),
                    ed25519: Pubkey::new_from_array([4; 32]),
                    keys: Vec::new(),
                    opened: Vec::new(),
                    closed: Vec::new(),
                    default: None,
                    key_defaults: Vec::new(),
                },
            ],
        }
    }

    #[test]
    fn an_account_is_stored_under_these_names_and_read_back() {
        let seed = record();
        let saved = serde_json::to_value(&seed).unwrap();
        let ed25519 = serde_json::to_value(Pubkey::new_from_array([3; 32])).unwrap();
        let ed25519_1 = serde_json::to_value(Pubkey::new_from_array([4; 32])).unwrap();
        assert_eq!(
            saved,
            json!({
                "id": "11111111111111111111111111111111",
                "label": "Treasury",
                "mark": "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1",
                "secret": serde_json::to_value(SecretBytes(vec![0x5e; 64])).unwrap(),
                "madeHere": true,
                "subs": [
                    {
                        "index": 0,
                        "ed25519": ed25519,
                        "keys": [{ "scheme": "falcon512", "key": "AQID" }],
                        "opened": [
                            { "type": "key" },
                            { "type": "signer" },
                            { "type": "vector", "scheme": "xmss" }
                        ],
                        "closed": [{ "type": "vector", "scheme": "mlDsa44" }],
                        "default": { "type": "signer" },
                        "keyDefaults": [{ "type": "signer" }]
                    },
                    { "index": 1, "label": "Payroll", "ed25519": ed25519_1 }
                ]
            })
        );
        let back: SeedRecord = serde_json::from_value(saved).unwrap();
        assert_eq!(back, seed);
    }

    #[test]
    fn keys_kept_under_their_earlier_name_still_read() {
        let mut saved = serde_json::to_value(record()).unwrap();
        let sub = &mut saved["subs"][0];
        let keys = sub["keys"].take();
        sub.as_object_mut().unwrap().remove("keys");
        sub["vectorKeys"] = keys;
        let back: SeedRecord = serde_json::from_value(saved).unwrap();
        assert_eq!(back, record());
    }

    #[test]
    fn a_key_is_kept_replaced_and_dropped() {
        let mut sub = record().subs[1].clone();
        assert_eq!(sub.key(SchemeId::MlDsa44), None);
        sub.keep_key(SchemeId::MlDsa44, vec![1]);
        sub.keep_key(SchemeId::MlDsa44, vec![2]);
        assert_eq!(sub.key(SchemeId::MlDsa44), Some(&[2u8][..]));
        assert_eq!(sub.keys.len(), 1);
        assert!(sub.drop_key(SchemeId::MlDsa44));
        assert!(!sub.drop_key(SchemeId::MlDsa44));
        assert_eq!(sub.key(SchemeId::MlDsa44), None);
    }

    #[test]
    fn what_is_empty_is_left_out_and_reads_back_empty() {
        let mut seed = record();
        seed.secret = None;
        seed.made_here = false;
        seed.subs.clear();
        let saved = serde_json::to_value(&seed).unwrap();
        assert_eq!(
            saved,
            json!({
                "id": "11111111111111111111111111111111",
                "label": "Treasury",
                "mark": "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1",
            })
        );
        assert_eq!(serde_json::from_value::<SeedRecord>(saved).unwrap(), seed);
    }

    #[test]
    fn a_source_is_stored_under_these_names_and_read_back() {
        let source = SeedSource {
            seed: SeedId([0x22; 16]),
            sub: 3,
            path: Some("m/44'/501'/3'".into()),
        };
        let saved = serde_json::to_value(&source).unwrap();
        assert_eq!(
            saved,
            json!({
                "seed": "22222222222222222222222222222222",
                "sub": 3,
                "path": "m/44'/501'/3'"
            })
        );
        assert_eq!(serde_json::from_value::<SeedSource>(saved).unwrap(), source);
        let plain = SeedSource {
            path: None,
            ..source
        };
        let saved = serde_json::to_value(&plain).unwrap();
        assert_eq!(
            saved,
            json!({ "seed": "22222222222222222222222222222222", "sub": 3 })
        );
        assert_eq!(serde_json::from_value::<SeedSource>(saved).unwrap(), plain);
    }

    #[test]
    fn every_kind_is_named_and_read_back() {
        let mut kinds = vec![
            (SeedKind::Key, json!({ "type": "key" })),
            (SeedKind::Signer, json!({ "type": "signer" })),
        ];
        for scheme in SchemeId::ALL {
            let name = serde_json::to_value(scheme).unwrap();
            assert!(name.is_string(), "a scheme is written by name: {name}");
            kinds.push((
                SeedKind::Vector { scheme },
                json!({ "type": "vector", "scheme": name }),
            ));
        }
        for (kind, json) in kinds {
            assert_eq!(serde_json::to_value(kind).unwrap(), json);
            assert_eq!(serde_json::from_value::<SeedKind>(json).unwrap(), kind);
        }
    }

    #[test]
    fn an_account_without_its_secret_keeps_the_rest_and_prints_no_seed() {
        let seed = record();
        let shown = format!("{seed:?}");
        assert!(
            shown.contains("redacted") && !shown.contains("94, 94"),
            "{shown}"
        );

        let copy = seed.without_secret();
        assert_eq!(copy.secret, None);
        assert_eq!(
            SeedRecord {
                secret: seed.secret.clone(),
                ..copy.clone()
            },
            seed
        );
        let text = serde_json::to_string(&copy).unwrap();
        let secret = serde_json::to_string(&SecretBytes(vec![0x5e; 64])).unwrap();
        assert!(!text.contains(secret.trim_matches('"')), "{text}");
    }
}

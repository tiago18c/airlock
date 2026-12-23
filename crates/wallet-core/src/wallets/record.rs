use crate::ids::WalletId;
use crate::keys::signer::{KeypairSigner, WalletSigner};
use crate::wallets::hardware::{DeviceSeen, HardwareVendor};
use crate::wallets::seeds::SeedSource;
use crate::wallets::squads::{Squad, SquadNetwork, SquadsProgram};
use crate::wallets::vector::{Origin, SchemeId};
use base64::Engine;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use solana_pubkey::Pubkey;
use std::collections::BTreeSet;
use wallet_vault::{SecretBytes, SecretString};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WalletRecord {
    pub id: WalletId,
    pub label: String,
    pub tags: BTreeSet<String>,
    pub kind: WalletKind,
    /// The account this wallet was made from, and the number under it. `None`
    /// for a standalone wallet. The record keeps its own key either way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SeedSource>,
    /// Whether the wallet is offered in the picker of the wallet the app acts
    /// as and in a site's connect request (D26). Every other list has it
    /// either way. A record from before reads as offered, and an offered one
    /// writes nothing.
    #[serde(default = "offered", skip_serializing_if = "is_offered")]
    pub offered: bool,
    /// When this wallet pays the fee of another wallet's transaction, that
    /// wallet sends the fee back in the same transaction (D29). Off unless
    /// set; only a wallet that can pay fees offers it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub refill_fees: bool,
}

/// A wallet is offered unless the person said otherwise.
fn offered() -> bool {
    true
}

fn is_offered(offered: &bool) -> bool {
    *offered
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum WalletKind {
    /// An offline wallet: the key is kept on another device, which signs
    /// what this one prepares.
    Offline {
        pubkey: Pubkey,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fee_payer: Option<WalletId>,
        /// A system nonce account whose authority is `pubkey`. A transaction
        /// this key signs for itself lives on it, so it stays valid however
        /// long the trip to the other device takes. Deprecated once the
        /// programmatic signer or Vector is on mainnet.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        durable_nonce: Option<Pubkey>,
        /// The network `durable_nonce` was made on, as
        /// [`Cluster::network_key`](crate::Cluster::network_key) names it. It
        /// is used there only. Missing in records from before, whose nonce
        /// is used wherever the chain has it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        nonce_network: Option<String>,
        /// Which path acts when this key is chosen. `None` is the key
        /// itself, on whatever lifetime it has.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        default_path: Option<OfflinePath>,
    },
    Keypair {
        /// 32-byte ed25519 seed (not the 64-byte keypair bytes).
        secret_seed: SecretBytes,
        /// The address of the key, so a copy without the seed still has it.
        /// Missing in records from before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pubkey: Option<Pubkey>,
    },
    Seed {
        mnemonic: SecretString,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        passphrase: Option<SecretString>,
        /// Concrete path, such as `m/44'/501'/0'/0'`.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pubkey: Option<Pubkey>,
        /// The words and passphrase kept here make another key than
        /// `pubkey`, so the wallet cannot sign. Airlock 0.6.1 and earlier
        /// dropped the spaces around a passphrase as it was stored, and
        /// showed the address made with them. Found at each unlock
        /// ([`WalletRecord::check_key`]); nothing else of the record changes.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        wrong_key: bool,
    },
    /// A hardware wallet: the key is on a Ledger, Trezor or Keystone the
    /// user holds, which signs once the user confirms on it. Nothing here
    /// is secret.
    Hardware {
        vendor: HardwareVendor,
        /// The key at `path`, read from the device when the wallet was added.
        pubkey: Pubkey,
        /// Concrete path, such as `m/44'/501'/0'/0'`.
        path: String,
        /// What names the device beyond the key: a Trezor's device id, or a
        /// Keystone's master fingerprint. A Ledger has none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<String>,
        /// The model and version last seen.
        #[serde(default)]
        seen: DeviceSeen,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fee_payer: Option<WalletId>,
        /// As for an offline wallet: for a Keystone round trip, or several
        /// devices one after another.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        durable_nonce: Option<Pubkey>,
        /// As for an offline wallet: the network its nonce was made on.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        nonce_network: Option<String>,
        /// As for an offline wallet: which path acts when this key is chosen.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        default_path: Option<OfflinePath>,
    },
    /// A typed signer (SIMD-0759): a key of a scheme other than Ed25519 that
    /// signs a v2 transaction itself and can pay its fee. Its address is
    /// derived from the scheme, the SHA-256 of `key` and `bump`, and the
    /// system program owns it, as it owns an Ed25519 key's. A vault that
    /// holds one is format 5: see `VaultData`.
    TypedSigner {
        /// The scheme of the key. Only ML-DSA-44 has a typed signer address.
        scheme: SchemeId,
        /// The public key, whole: a v2 transaction carries it beside the
        /// signature.
        key: PublicBytes,
        /// The bump of the address, the canonical one.
        bump: u8,
        /// The private key, as the scheme's Vector wallet keeps it: for
        /// ML-DSA-44, FIPS 204's 2,560-byte encoding. Empty in a copy
        /// without secrets, and for a key on another device.
        secret: SecretBytes,
        /// The key is on another device, which exported it with its
        /// account (`VaultData::add_seed_keys`): this one shows the address,
        /// builds for it and hands what it builds over to be signed, as it
        /// does for an offline wallet. Its secret is empty. Written only
        /// when set, so a record of a key held here reads and writes as it
        /// did before.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        elsewhere: bool,
    },
    /// A programmatic signer: an address with no key of its own, that a
    /// program lets an authority key act for. The authority signs an
    /// authorization, never a transaction, so it needs no funds and can stay
    /// offline. A hot wallet relays what it authorized.
    Programmatic {
        /// The program that stands behind the address, and what it needs.
        protocol: Protocol,
        /// Where the authority key is.
        authority: Authority,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fee_payer: Option<WalletId>,
    },
    Squads {
        #[serde(default)]
        program: SquadsProgram,
        /// The multisig account (v4) or the settings account (smart account).
        multisig: Pubkey,
        /// Where the funds are.
        vault: Pubkey,
        /// As the chain had them when the multisig was last read, by the
        /// cluster the app was on. Empty when it never was.
        #[serde(default)]
        members: Vec<Pubkey>,
        #[serde(default)]
        threshold: u16,
        /// What each of `members` may do, in the same order: a sum of the
        /// `PERMISSION_*` values. Empty in a record from before it was kept,
        /// until the multisig is read again.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        permissions: Vec<u8>,
        /// Seconds an approved proposal waits before it can be executed.
        #[serde(default, skip_serializing_if = "is_zero")]
        time_lock: u32,
        /// The key that changes the members and threshold without a vote,
        /// when the multisig has one. See
        /// [`SquadState::config_authority`](crate::wallets::squads::SquadState::config_authority).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        config_authority: Option<Pubkey>,
        /// v4: where closed transaction accounts' rent goes, when closing is
        /// on.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rent_collector: Option<Pubkey>,
        /// The wallet on this device that acts as a member.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        member_wallet: Option<WalletId>,
        /// Other wallets on this device that approve together with the acting
        /// member, in one transaction.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        approves_with: Vec<WalletId>,
        /// The durable nonce account a combined approval advances when an offline
        /// wallet votes in it. Its authority has to be the fee payer or one of the
        /// plain keys that vote.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approval_nonce: Option<Pubkey>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fee_payer: Option<WalletId>,
        /// Smart account: the network it is on. `None` in a record from
        /// before it was kept, until it is read again, and for a v4
        /// multisig, whose address is its own on every network.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        network: Option<SquadNetwork>,
        /// Smart account: it was created from this device and its creation
        /// was not seen on chain yet, so its number may still go to someone
        /// else. The key that pays for and signs the creation.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pending: Option<Pubkey>,
        /// Smart account: the app is on another network than `network`. Set
        /// as the wallets are shown ([`VaultData::on`](crate::VaultData::on))
        /// and never saved.
        #[serde(skip)]
        elsewhere: bool,
    },
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

fn is_empty_secret(value: &SecretString) -> bool {
    value.0.is_empty()
}

fn no_secret() -> SecretString {
    SecretString(String::new())
}

/// The program behind a programmatic signer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "name", rename_all = "camelCase")]
pub enum Protocol {
    /// `solana-program/ed25519-programmatic-signer`. The address is derived
    /// from `authority` and never becomes an account.
    Ed25519Signer {
        authority: Pubkey,
        /// The nonce account that orders this signer's actions, held by
        /// the signer program. A record made for the three programs before
        /// it kept another program's account as `nonce`, which is not read.
        #[serde(
            default,
            rename = "signerNonce",
            skip_serializing_if = "Option::is_none"
        )]
        nonce: Option<Pubkey>,
    },
    /// A Vector account: an account of the Vector program, which has to be
    /// initialized, controlled by a key of `scheme`.
    Vector {
        scheme: SchemeId,
        /// The program this wallet was made under. The address is derived
        /// under it, so a wallet does not move when a program is deployed
        /// again somewhere else.
        program: Pubkey,
        /// The key the account is created with, or the one the program's
        /// `Migrate` gave it (see `origin`). It names the account for life
        /// unless it was moved: for a scheme whose key is replaced, this is
        /// the first one.
        key: PublicBytes,
        /// The scheme and key the account was created with, when this app
        /// moved it to `scheme` and `key` with the program's `Migrate`. They
        /// name the account: its address and seed are theirs. `None` for an
        /// account `key` names.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        origin: Option<VectorOrigin>,
        /// The next XMSS public key to rotate into, when another device
        /// (or this one) has exported it. Cleared after the new key is
        /// installed in this record.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next_pubkey: Option<PublicBytes>,
        /// The seed that belongs with `next_pubkey`, when this device made
        /// it. Installed into `Authority::Held` after the rotation lands.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next_secret: Option<SecretBytes>,
        /// The seed `Authority::Held` had before the last rotation was
        /// installed. Never signs: it is kept for when a device installed a
        /// rotation that had not landed, which would otherwise leave the
        /// account held by a key nobody has.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retired_secret: Option<SecretBytes>,
        /// The recovery phrase the keys are made from, for a key kept here
        /// that moves on. `Authority::Held` keeps the seed of the key that
        /// signs now, which is key number `index` of the phrase.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        phrase: Option<KeyPhrase>,
    },
}

/// What a Vector account was created with, once it was moved to another key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VectorOrigin {
    pub scheme: SchemeId,
    /// As its holder had it; for XMSS, the first key.
    pub key: PublicBytes,
}

/// The recovery phrase a Vector wallet's hash-based keys are made from, and
/// which of its keys signs now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyPhrase {
    /// Empty when the wallet was made from an account, whose seed the next
    /// keys come from.
    #[serde(default = "no_secret", skip_serializing_if = "is_empty_secret")]
    pub words: SecretString,
    /// The number of the key that signs now.
    pub index: u32,
    /// Made again from the phrase on this device. A lost copy may have
    /// signed with leaves of the key the account holds that the chain has
    /// not seen, so nothing is signed with it but a move to the next key,
    /// at its last leaf.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub restored: bool,
    /// How many of the leaves kept for recovery each of the phrase's keys,
    /// by number, has signed with here, written before each signs. The leaf
    /// marks count the same, and the higher of the two counts: a copy of
    /// either file that is lost or older gives fewer attempts, never a
    /// recovery leaf signed again over another message. A vault from
    /// before it reads as none spent, and leaves it to the marks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recovery_spent: Vec<RecoverySpent>,
}

/// How many recovery leaves the phrase's key number `key` spent here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoverySpent {
    pub key: u32,
    pub spent: u32,
}

impl KeyPhrase {
    /// The recovery leaves of the key that signs now that this vault has
    /// recorded as spent.
    pub fn recovery_spent_now(&self) -> u32 {
        self.recovery_spent_of(self.index)
    }

    /// How many recovery leaves key number `key` of the phrase has spent,
    /// as this record counts them.
    pub fn recovery_spent_of(&self, key: u32) -> u32 {
        self.recovery_spent
            .iter()
            .find(|entry| entry.key == key)
            .map_or(0, |entry| entry.spent)
    }

    /// Record that the key that signs now has spent `spent` recovery leaves.
    pub fn set_recovery_spent_now(&mut self, spent: u32) {
        let key = self.index;
        match self
            .recovery_spent
            .iter_mut()
            .find(|entry| entry.key == key)
        {
            Some(entry) => entry.spent = spent,
            None => self.recovery_spent.push(RecoverySpent { key, spent }),
        }
    }
}

/// The two ways an offline key acts without its transaction expiring on the
/// way to the other device.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OfflinePath {
    /// Its programmatic signer acts: a wallet of its own, at another address,
    /// whose authorizations wait on an signer nonce.
    Programmatic,
    /// The key itself acts, on its durable nonce. Deprecated once the
    /// programmatic signer or Vector is on mainnet.
    DurableNonce,
}

/// Why a smart account has no address on this device for now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SquadAbsence {
    /// It was created here, and its creation was not seen on chain yet.
    Pending,
    /// The app is on another network than it is, or cannot tell where it is.
    Elsewhere,
}

/// Where the key that signs a programmatic signer's authorizations is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "camelCase")]
pub enum Authority {
    /// It is a wallet of this device: a hot wallet that holds the key, or an
    /// offline wallet when another device does. An Ed25519 key only.
    Wallet { wallet: WalletId },
    /// It is kept in this record. A key of a scheme other than Ed25519 has
    /// no address and pays no fee, so it is not a wallet of its own. Only a
    /// Vector account has one.
    Held {
        secret: SecretBytes,
        /// The next leaf to sign with, for a scheme whose key signs once per
        /// leaf. Zero otherwise.
        next_leaf: u32,
    },
    /// It is somewhere this app does not manage.
    Outside,
}

impl Authority {
    /// The wallet of this device that stands for the key, when one does.
    pub fn of(wallet: Option<WalletId>) -> Self {
        match wallet {
            Some(wallet) => Self::Wallet { wallet },
            None => Self::Outside,
        }
    }

    pub fn wallet(&self) -> Option<WalletId> {
        match self {
            Self::Wallet { wallet } => Some(*wallet),
            Self::Held { .. } | Self::Outside => None,
        }
    }
}

/// What a Vector wallet is controlled by, borrowed from its record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VectorSettings<'a> {
    pub scheme: SchemeId,
    /// The key the account was created with, or moved to.
    pub key: &'a [u8],
    pub authority: &'a Authority,
    /// The scheme and key the account was created with, when it was moved
    /// to `scheme` and `key` since: what names it.
    pub origin: Option<Origin<'a>>,
}

impl<'a> VectorSettings<'a> {
    /// The scheme and key that name the account: its origin, or the ones
    /// that sign for it now.
    pub fn named_by(&self) -> Origin<'a> {
        self.origin.unwrap_or((self.scheme, self.key))
    }
}

/// Bytes that are no secret, such as a public key too long to be an address.
/// Stored as base64.
#[derive(Clone, PartialEq, Eq)]
pub struct PublicBytes(pub Vec<u8>);

impl std::fmt::Debug for PublicBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PublicBytes({} bytes)", self.0.len())
    }
}

impl Serialize for PublicBytes {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&base64::engine::general_purpose::STANDARD.encode(&self.0))
    }
}

impl<'de> Deserialize<'de> for PublicBytes {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        base64::engine::general_purpose::STANDARD
            .decode(text)
            .map(Self)
            .map_err(serde::de::Error::custom)
    }
}

/// How a wallet is grouped on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WalletClass {
    /// The key is in this vault.
    Hot,
    Hardware,
    /// An on-chain program decides who may act: Squads, a programmatic signer.
    SmartContract,
    /// The key is on another device.
    Offline,
}

impl WalletRecord {
    /// An offline wallet: `pubkey` is a key kept on another device.
    pub fn offline(label: impl Into<String>, pubkey: Pubkey) -> Self {
        Self {
            id: WalletId::new(),
            label: label.into(),
            tags: BTreeSet::new(),
            source: None,
            offered: true,
            refill_fees: false,
            kind: WalletKind::Offline {
                pubkey,
                fee_payer: None,
                durable_nonce: None,
                nonce_network: None,
                default_path: None,
            },
        }
    }

    /// A hardware wallet: `pubkey` is the key at `path` on a device of
    /// `vendor`, as read from it.
    pub fn hardware(
        label: impl Into<String>,
        vendor: HardwareVendor,
        pubkey: Pubkey,
        path: impl Into<String>,
    ) -> Self {
        Self {
            id: WalletId::new(),
            label: label.into(),
            tags: BTreeSet::new(),
            source: None,
            offered: true,
            refill_fees: false,
            kind: WalletKind::Hardware {
                vendor,
                pubkey,
                path: path.into(),
                device: None,
                seen: DeviceSeen::default(),
                fee_payer: None,
                durable_nonce: None,
                nonce_network: None,
                default_path: None,
            },
        }
    }

    pub fn from_keypair_seed(label: impl Into<String>, secret_seed: [u8; 32]) -> Self {
        let pubkey = KeypairSigner::from_seed(&secret_seed)
            .ok()
            .map(|signer| signer.pubkey());
        Self {
            id: WalletId::new(),
            label: label.into(),
            tags: BTreeSet::new(),
            source: None,
            offered: true,
            refill_fees: false,
            kind: WalletKind::Keypair {
                secret_seed: SecretBytes(secret_seed.to_vec()),
                pubkey,
            },
        }
    }

    /// `passphrase` is kept exactly as given: a space around it makes other
    /// keys. Only an empty one is none.
    pub fn from_seed_phrase(
        label: impl Into<String>,
        mnemonic: impl Into<String>,
        passphrase: Option<String>,
        path: impl Into<String>,
        pubkey: Pubkey,
    ) -> Self {
        let passphrase = passphrase
            .filter(|value| !value.is_empty())
            .map(SecretString);
        Self {
            id: WalletId::new(),
            label: label.into(),
            tags: BTreeSet::new(),
            source: None,
            offered: true,
            refill_fees: false,
            kind: WalletKind::Seed {
                mnemonic: SecretString(mnemonic.into()),
                passphrase,
                path: path.into(),
                pubkey: Some(pubkey),
                wrong_key: false,
            },
        }
    }

    /// An Ed25519 programmatic signer for `authority`. `authority_wallet` is
    /// the wallet of this device that stands for that key, if one does.
    pub fn programmatic(
        label: impl Into<String>,
        authority: Pubkey,
        authority_wallet: Option<WalletId>,
    ) -> Self {
        Self {
            id: WalletId::new(),
            label: label.into(),
            tags: BTreeSet::new(),
            source: None,
            offered: true,
            refill_fees: false,
            kind: WalletKind::Programmatic {
                protocol: Protocol::Ed25519Signer {
                    authority,
                    nonce: None,
                },
                authority: Authority::of(authority_wallet),
                fee_payer: None,
            },
        }
    }

    /// A Vector account of `key` under `scheme`, in the program at `program`.
    pub fn vector(
        label: impl Into<String>,
        scheme: SchemeId,
        program: Pubkey,
        key: Vec<u8>,
        authority: Authority,
    ) -> Self {
        Self {
            id: WalletId::new(),
            label: label.into(),
            tags: BTreeSet::new(),
            source: None,
            offered: true,
            refill_fees: false,
            kind: WalletKind::Programmatic {
                protocol: Protocol::Vector {
                    scheme,
                    program,
                    key: PublicBytes(key),
                    origin: None,
                    next_pubkey: None,
                    next_secret: None,
                    retired_secret: None,
                    phrase: None,
                },
                authority,
                fee_payer: None,
            },
        }
    }

    /// A Squads multisig, spending from its first vault.
    pub fn squads(
        label: impl Into<String>,
        squad: Squad,
        members: Vec<Pubkey>,
        threshold: u16,
    ) -> Self {
        Self {
            id: WalletId::new(),
            label: label.into(),
            tags: BTreeSet::new(),
            source: None,
            offered: true,
            refill_fees: false,
            kind: WalletKind::Squads {
                program: squad.program,
                multisig: squad.address,
                vault: squad.vault(0),
                members,
                threshold,
                permissions: Vec::new(),
                time_lock: 0,
                config_authority: None,
                rent_collector: None,
                member_wallet: None,
                approves_with: Vec::new(),
                approval_nonce: None,
                fee_payer: None,
                network: None,
                pending: None,
                elsewhere: false,
            },
        }
    }

    /// What kind of wallet this is, in a few words for a list.
    pub fn summary(&self) -> String {
        match &self.kind {
            WalletKind::Offline { .. } => "key on another device".into(),
            WalletKind::Keypair { .. } => "private key".into(),
            WalletKind::TypedSigner {
                scheme,
                elsewhere: true,
                ..
            } => format!("{} key on another device", scheme.label()),
            WalletKind::TypedSigner { scheme, .. } => format!("{} key", scheme.label()),
            WalletKind::Seed { path, .. } => {
                if path.is_empty() {
                    "seed".into()
                } else {
                    format!("seed · {path}")
                }
            }
            WalletKind::Hardware { vendor, path, .. } => {
                format!("{} · {path}", vendor.label())
            }
            WalletKind::Programmatic {
                protocol: Protocol::Ed25519Signer { .. },
                ..
            } => "programmatic signer".into(),
            WalletKind::Programmatic {
                protocol: Protocol::Vector { scheme, .. },
                ..
            } => format!("Vector wallet · {}", scheme.label()),
            WalletKind::Squads {
                program,
                members,
                threshold,
                ..
            } => {
                let name = match program {
                    SquadsProgram::V4 => "Squads v4",
                    SquadsProgram::SmartAccount => "Squads smart account",
                };
                if members.is_empty() {
                    name.into()
                } else {
                    format!("{name} · {threshold} of {}", members.len())
                }
            }
        }
    }
}

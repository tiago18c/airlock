//! The signing schemes, their sizes, what an account is created with and
//! what it stores, and its address.
//!
//! A scheme is a verifier program: the account names it in its header and
//! in its address, and its `Verify` checks the account's signatures. A key
//! is taken here as its holder has it (an Ed25519 key, Falcon-512's 897-byte
//! wire key, ML-DSA-44's 1,312-byte key, an XMSS key of 41 bytes, MAYO-2's
//! 2,928-byte key). From it
//! this module derives two things:
//!
//! - its *initial key* ([`initial_key`]): what `Initialize` is given, and
//!   what the account's seed and address are made from;
//! - its *identity* ([`stored_identity`]): what a complete account stores
//!   after its header, and what its verifier reads. `Initialize` writes the
//!   initial key, then appends whatever the verifier's `Expand` returns.
//!
//! | Scheme     | Key   | Initial key                      | Identity                                |
//! |------------|-------|----------------------------------|-----------------------------------------|
//! | Ed25519    | 32    | the key                          | the same                                |
//! | Falcon-512 | 897   | 1,024: the key prepared (its NTT done) | the same                          |
//! | ML-DSA-44  | 1,312 | the key                          | 21,856: the key, then 20,544 of it expanded |
//! | XMSS       | 41    | 45: leaf 0, then the key         | 45: the lowest leaf that may sign (u32 LE), then the key |
//! | MAYO-2     | 2,928 | the key                          | 122,640: the key, then 119,712 of it prepared |
//!
//! The address is made from the initial key, so for XMSS from the key at
//! leaf 0, for good.
//!
//! An account's *state* is the start of its identity that its key changes
//! as it signs, [`SchemeId::state_len`] bytes, which `Initialize` sets and
//! the verifier checks: XMSS's lowest leaf, 4 bytes; none for the others.
//! A `Verify` of an account with a state carries updates of it before the
//! signature ([`SchemeId::verify_len`]), which `Advance` writes over it.

use super::VectorError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use solana_pubkey::Pubkey;

/// First seed of every Vector account's address.
pub const VECTOR_SEED: &[u8] = b"vector";

/// Bytes of the header every Vector account starts with. Its identity
/// follows it.
pub const HEADER_LEN: usize = vector_interface::IDENTITY;

/// Where the header keeps the verifier: after the nonce and the seed.
pub(super) const VERIFIER_OFFSET: usize = 64;
/// Where the header keeps the slot the account was created in (u64 LE).
pub(super) const CREATED_OFFSET: usize = 96;
/// Where the header keeps the account's bump, then its system PDA's.
pub(super) const BUMP_OFFSET: usize = 104;
/// Where the header keeps the length of the key the account was given (u16
/// LE): zero in an account made before the program kept it.
pub(super) const KEY_LEN_OFFSET: usize = vector_interface::KEY_LEN;
/// Where the header keeps the length of the account's state (u16 LE).
pub(super) const STATE_LEN_OFFSET: usize = vector_interface::STATE_LEN;
/// Where the header says whether the identity is a commitment to the key a
/// `Migrate` named, `SHA256(verifier || key)`, which only that key's
/// `Initialize` replaces: not zero while it is.
pub(super) const COMMITMENT_OFFSET: usize = vector_interface::STATE_LEN + 2;

/// Bytes the app reads of a Vector account to know what it is: its header
/// and [`SchemeId::head_identity_len`] of its identity, for the scheme
/// that needs the most. A read of this much says where an account stands,
/// its nonce and its key, and not what a verifier adds to the key.
pub const HEAD_LEN: usize = {
    let mut most = 0;
    let mut index = 0;
    while index < SchemeId::ALL.len() {
        let len = SchemeId::ALL[index].head_identity_len();
        if len > most {
            most = len;
        }
        index += 1;
    }
    HEADER_LEN + most
};

/// The most bytes an account grows by in one instruction: what the runtime
/// allows (`MAX_PERMITTED_DATA_INCREASE`).
const GROWTH_PER_INSTRUCTION: usize = 10_240;

/// The eight Ed25519 points of order dividing 8, in their canonical
/// encodings. An account of one could never sign, or for a non-canonical
/// encoding anyone could; the verifier refuses their signatures, so the app
/// refuses the keys before an account is made for one.
const ED25519_SMALL_ORDER: [[u8; 32]; 8] = {
    let mut points = [[0u8; 32]; 8];
    // Order 1: (0, 1).
    points[0][0] = 1;
    // Order 2: (0, -1).
    points[1] = [
        0xec, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        0xff, 0x7f,
    ];
    // Order 4: (+-sqrt(-1), 0). points[2] stays all zeros.
    points[3][31] = 0x80;
    // Order 8.
    points[4] = [
        0xc7, 0x17, 0x6a, 0x70, 0x3d, 0x4d, 0xd8, 0x4f, 0xba, 0x3c, 0x0b, 0x76, 0x0d, 0x10, 0x67,
        0x0f, 0x2a, 0x20, 0x53, 0xfa, 0x2c, 0x39, 0xcc, 0xc6, 0x4e, 0xc7, 0xfd, 0x77, 0x92, 0xac,
        0x03, 0x7a,
    ];
    points[5] = points[4];
    points[5][31] = 0xfa;
    points[6] = [
        0x26, 0xe8, 0x95, 0x8f, 0xc2, 0xb2, 0x27, 0xb0, 0x45, 0xc3, 0xf4, 0x89, 0xf2, 0xef, 0x98,
        0xf0, 0xd5, 0xdf, 0xac, 0x05, 0xd3, 0xc6, 0x33, 0x39, 0xb1, 0x38, 0x02, 0x88, 0x6d, 0x53,
        0xfc, 0x05,
    ];
    points[7] = points[6];
    points[7][31] = 0x85;
    points
};

/// Whether an Ed25519 encoding's y (the low 255 bits) is at least
/// p = 2^255 - 19: a second encoding of a point with a small y.
fn ed25519_y_not_reduced(key: &[u8; 32]) -> bool {
    key[31] & 0x7f == 0x7f && key[1..31].iter().all(|&byte| byte == 0xff) && key[0] >= 0xed
}

/// A signing scheme this app signs with. Each is the verifier program that
/// checks its signatures ([`Self::verifier`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SchemeId {
    Ed25519,
    /// Not on the web build (D3).
    Falcon512,
    MlDsa44,
    /// Hash-based, 256 signatures per key, and each leaf signs once.
    Xmss,
    /// MAYO-2 of NIST's round 3 of additional signatures: a candidate, not a
    /// standard. Its account takes six transactions to create.
    Mayo2,
}

impl SchemeId {
    pub const ALL: [Self; 5] = [
        Self::Ed25519,
        Self::Falcon512,
        Self::MlDsa44,
        Self::Xmss,
        Self::Mayo2,
    ];

    /// The verifier program of this scheme: what an account of it names in
    /// its header and its address, and the program of its `Verify`.
    pub const fn verifier(self) -> Pubkey {
        match self {
            Self::Ed25519 => vector_ed25519::ID,
            Self::Falcon512 => vector_falcon512::ID,
            Self::MlDsa44 => vector_mldsa44::ID,
            Self::Xmss => vector_xmss::ID,
            Self::Mayo2 => vector_mayo2::ID,
        }
    }

    /// The scheme whose verifier is `verifier`, when this build knows it.
    pub fn from_verifier(verifier: &Pubkey) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|scheme| scheme.verifier() == *verifier)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Ed25519 => "Ed25519",
            Self::Falcon512 => "Falcon-512",
            Self::MlDsa44 => "ML-DSA-44",
            Self::Xmss => "XMSS",
            Self::Mayo2 => "MAYO-2",
        }
    }

    /// The article [`Self::label`] is said with: "an Ed25519 key", "a
    /// Falcon-512 key".
    pub const fn article(self) -> &'static str {
        match self {
            Self::Ed25519 | Self::MlDsa44 | Self::Xmss => "an",
            Self::Falcon512 | Self::Mayo2 => "a",
        }
    }

    /// A key of this scheme other than `was`'s, in words: "another Ed25519
    /// key" when `was` is this scheme, "an ML-DSA-44 key" otherwise.
    pub fn key_after(self, was: SchemeId) -> String {
        if self == was {
            format!("another {} key", self.label())
        } else {
            format!("{} {} key", self.article(), self.label())
        }
    }

    /// Bytes of a key as its holder has it: what a wallet record keeps,
    /// what a person pastes, and what [`address`] and the builders take.
    pub const fn key_len(self) -> usize {
        match self {
            Self::Ed25519 => vector_ed25519::IDENTITY_LEN,
            Self::Falcon512 => vector_falcon512::PUBLIC_KEY_LEN,
            Self::MlDsa44 => vector_mldsa44::PUBLIC_KEY_LEN,
            Self::Xmss => vector_xmss::PUBLIC_KEY_LEN,
            Self::Mayo2 => vector_mayo2::PUBLIC_KEY_LEN,
        }
    }

    /// Bytes of the initial key: what `Initialize` is given and the address
    /// is made from ([`initial_key`]). The header keeps this length.
    pub const fn initial_key_len(self) -> usize {
        match self {
            Self::Ed25519 => vector_ed25519::IDENTITY_LEN,
            Self::Falcon512 => vector_falcon512::IDENTITY_LEN,
            Self::MlDsa44 => vector_mldsa44::PUBLIC_KEY_LEN,
            Self::Xmss => XMSS_IDENTITY_LEN,
            Self::Mayo2 => vector_mayo2::PUBLIC_KEY_LEN,
        }
    }

    /// Bytes of the identity: what a complete account of this scheme stores
    /// after its header, and what its verifier reads ([`stored_identity`]).
    pub const fn identity_len(self) -> usize {
        match self {
            Self::Ed25519 => vector_ed25519::IDENTITY_LEN,
            Self::Falcon512 => vector_falcon512::IDENTITY_LEN,
            Self::MlDsa44 => vector_mldsa44::IDENTITY_LEN,
            Self::Xmss => XMSS_IDENTITY_LEN,
            Self::Mayo2 => vector_mayo2::IDENTITY_LEN,
        }
    }

    /// Bytes of one signature in a `Verify`.
    pub const fn signature_len(self) -> usize {
        match self {
            Self::Ed25519 => vector_ed25519::SIGNATURE_LEN,
            Self::Falcon512 => vector_falcon512::SIGNATURE_LEN,
            Self::MlDsa44 => vector_mldsa44::SIGNATURE_LEN,
            Self::Xmss => vector_xmss::SIGNATURE_LEN,
            Self::Mayo2 => vector_mayo2::SIGNATURE_LEN,
        }
    }

    /// Bytes of the account's state: the start of its identity that its key
    /// changes as it signs, which the header keeps and every `Initialize`
    /// names. XMSS's lowest leaf that may sign, 4; none for the others,
    /// whose key never changes.
    pub const fn state_len(self) -> u16 {
        match self {
            Self::Xmss => vector_xmss::STATE_LEN,
            Self::Ed25519 | Self::Falcon512 | Self::MlDsa44 | Self::Mayo2 => 0,
        }
    }

    /// Bytes of the update a `Verify` of this scheme carries, the state the
    /// account holds after it: XMSS's next leaf, 4; none for the others.
    pub const fn update_len(self) -> usize {
        self.state_len() as usize
    }

    /// Bytes of a `Verify`'s data: for XMSS its one update, the next leaf
    /// over the whole state (a count, an offset, a length, then the leaf),
    /// then the signature; for the others the signature alone.
    pub const fn verify_len(self) -> usize {
        if self.is_stateful() {
            UPDATE_HEADER_LEN + self.update_len() + self.signature_len()
        } else {
            self.signature_len()
        }
    }

    /// Compute units one signer of this scheme was measured to cost an
    /// advance (its `Verify` and its part of the `Advance`), with no margin:
    /// what decides whether signers fit in one transaction at all
    /// (`MAX_CU_LIMIT`, 1,400,000). From the deployed
    /// programs on LiteSVM; the hashing grows a little with the transaction.
    pub const fn signature_cu(self) -> u32 {
        match self {
            Self::Ed25519 => 13_600,
            // 180K, varying a little with the key and the signature.
            Self::Falcon512 => 182_000,
            Self::MlDsa44 => 262_000,
            Self::Xmss => 38_000,
            // Varies with the key and the signature: a transfer signed by
            // one took 431,765 on average (standard deviation 2,884, at most
            // 440,168 of 1,368), by three 1,293,157 (5,272, at most
            // 1,308,316 of 552). Set so that a whole advance, with the
            // 10,000 counted beside its signatures, is over four deviations
            // under its count, whether one, two or three sign it.
            Self::Mayo2 => 436_000,
        }
    }

    /// Compute units one signer of this scheme costs an advance (its
    /// `Verify` and its part of the `Advance`), with a fifth more for
    /// margin: what a transaction asks for ([`Self::signature_cu`] is
    /// what it takes). From the fork's measurements on local SBPF; the
    /// hashing grows with the transaction.
    pub const fn advance_cu(self) -> u32 {
        match self {
            // 13.6K measured.
            Self::Ed25519 => 16_400,
            // 180K measured; it varies a little with the key and signature.
            Self::Falcon512 => 216_000,
            // 262K measured.
            Self::MlDsa44 => 314_400,
            // 38.0K measured.
            Self::Xmss => 45_600,
            // 429K measured: the verifier's `Verify` alone is 426.5K.
            Self::Mayo2 => 515_000,
        }
    }

    /// Bytes of a complete account.
    pub const fn account_len(self) -> usize {
        HEADER_LEN + self.identity_len()
    }

    /// Bytes of an account's identity the app reads: all of it, but for
    /// ML-DSA-44 and MAYO-2, whose identity is the key and then the key
    /// prepared for the verifier, only the key. What the verifier adds is
    /// the chain's to check, and reading it would take 21 KB and 122 KB an
    /// account.
    pub const fn head_identity_len(self) -> usize {
        match self {
            Self::MlDsa44 | Self::Mayo2 => self.key_len(),
            Self::Ed25519 | Self::Falcon512 | Self::Xmss => self.identity_len(),
        }
    }

    /// The bytes the `Initialize`s still to come append to an account of
    /// this scheme, one entry per `Initialize`, in order, as the program
    /// counts them: each asks the verifier's `Expand` at least once, and
    /// again while the account can still grow by a whole answer (1,024
    /// bytes) in the one instruction (10,240 bytes), appending each answer
    /// that fits. Every answer but the last is 1,024 bytes; a shorter one,
    /// nothing included, is the last, and the `Initialize` that gets it
    /// writes the nonce. `len` is the account's length now, or `None` when
    /// there is no account yet: then the first `Initialize` creates it with
    /// the initial key, which this does not count. A complete account needs
    /// none, but a length is no proof of that: its nonce is.
    pub fn initialize_appends(self, len: Option<usize>) -> Vec<usize> {
        const ANSWER: usize = vector_interface::EXPAND_LEN;
        let whole = self.account_len();
        let (mut len, mut limit) = match len {
            None => (HEADER_LEN + self.initial_key_len(), GROWTH_PER_INSTRUCTION),
            Some(len) => (len, len + GROWTH_PER_INSTRUCTION),
        };
        let mut calls = Vec::new();
        loop {
            let mut appended = 0;
            loop {
                let answer = ANSWER.min(whole.saturating_sub(len));
                if len + answer > limit {
                    break;
                }
                len += answer;
                appended += answer;
                if answer < ANSWER {
                    calls.push(appended);
                    return calls;
                }
                if len + ANSWER > limit {
                    break;
                }
            }
            calls.push(appended);
            limit = len + GROWTH_PER_INSTRUCTION;
        }
    }

    /// How many `Initialize`s create an account of this scheme, the first
    /// with the initial key and the rest without. One for Ed25519,
    /// Falcon-512 and XMSS; three for ML-DSA-44, whose identity grows by
    /// 20,544 bytes; twelve for MAYO-2, whose grows by 119,712.
    pub fn initialize_count(self) -> usize {
        self.initialize_appends(None).len()
    }

    /// How many `Initialize`s go in one transaction, under the 1.4M compute
    /// units a transaction may use: ML-DSA-44's three fit one, about 1.1M;
    /// a MAYO-2 call that appends ten pieces is about 600K, so two. When
    /// they no longer fit, [`Self::initialize_transactions_of`] plans one a
    /// transaction.
    pub const fn initializes_per_transaction(self) -> usize {
        match self {
            Self::Ed25519 | Self::Falcon512 | Self::Xmss => 1,
            Self::MlDsa44 => 3,
            Self::Mayo2 => 2,
        }
    }

    /// How the `Initialize`s still to come for an account of `len` bytes
    /// ([`Self::initialize_appends`]) go into transactions: how many in
    /// each, in order. One transaction for every scheme but MAYO-2, whose
    /// twelve take six from the start, two a transaction. A last
    /// `Initialize` that would append nothing and only write the nonce goes
    /// with the transaction before it. Every `Initialize` after the first
    /// carries no key, so anyone may
    /// send it, and each continues the account from where it is: a creation
    /// that stopped goes on with the transactions still to come.
    pub fn initialize_transactions(self, len: Option<usize>) -> Vec<usize> {
        self.initialize_transactions_of(len, self.initializes_per_transaction())
    }

    /// [`Self::initialize_transactions`], with at most `per` `Initialize`s
    /// a transaction (at least one).
    pub fn initialize_transactions_of(self, len: Option<usize>, per: usize) -> Vec<usize> {
        let appends = self.initialize_appends(len);
        let per = per.max(1);
        let mut transactions: Vec<usize> = appends.chunks(per).map(<[usize]>::len).collect();
        // A last `Initialize` that appends nothing costs little: it goes with
        // the transaction before it.
        if transactions.len() > 1 && transactions.last() == Some(&1) && appends.last() == Some(&0) {
            transactions.pop();
            if let Some(last) = transactions.last_mut() {
                *last += 1;
            }
        }
        transactions
    }

    /// Compute units each transaction of [`Self::initialize_transactions`]
    /// asks for, with margin. `None` for the default, which every scheme
    /// but ML-DSA-44 and MAYO-2 fits: their `Initialize`s expand the key,
    /// about 1.1M for ML-DSA-44's three and up to 1.21M for two of MAYO-2's.
    pub const fn initialize_cu(self) -> Option<u32> {
        match self {
            Self::MlDsa44 | Self::Mayo2 => Some(1_400_000),
            Self::Ed25519 | Self::Falcon512 | Self::Xmss => None,
        }
    }

    /// Compute units the program's `Migrate` to a key of this scheme and
    /// the key's first `Initialize`, sent with it, take besides the
    /// signature and the `Passthrough` around the `Migrate`, with margin:
    /// what the `Initialize`'s calls of the verifier's `Expand` take. Up
    /// to about 605K for MAYO-2's and 375K for ML-DSA-44's; the others
    /// expand nothing, and the rest is the rent it tops up.
    pub const fn migrate_cu(self) -> u32 {
        match self {
            Self::MlDsa44 | Self::Mayo2 => 700_000,
            Self::Ed25519 | Self::Falcon512 | Self::Xmss => 100_000,
        }
    }

    /// A key of this scheme signs a limited number of times, and a device
    /// has to remember how many it has used (or rotate every time).
    pub const fn is_stateful(self) -> bool {
        matches!(self, Self::Xmss)
    }

    /// The first eight hex characters of a nonce, for the Sign screen and
    /// the wallet row. Both devices of a pair show the same digits so a
    /// wrong note is obvious.
    pub fn show_nonce(nonce: &[u8; 32]) -> String {
        hex::encode(&nonce[..4])
    }

    /// The SHA-256 of a public key that is not an Ed25519 key, as its
    /// holder has it: what names a Falcon-512, XMSS or MAYO-2 key. It is no
    /// address. An ML-DSA-44 key has an address of its own under a proposal
    /// (`typed_signer_address`, SIMD-0759), which is not this hash, and is
    /// named by that address ([`Self::show_key`]).
    pub fn key_hash(key: &[u8]) -> [u8; 32] {
        Sha256::digest(key).into()
    }

    /// The address a key of this scheme signs for itself, when its scheme
    /// has one: an ML-DSA-44 key's typed signer address (SIMD-0759), at its
    /// canonical bump. `None` for any other scheme (an Ed25519 key is its
    /// address already), and for bytes that are no key.
    pub fn key_address(self, key: &[u8]) -> Option<Pubkey> {
        match self {
            Self::MlDsa44 => solana_typed_signature::find_address(
                solana_typed_signature::SignatureScheme::MlDsa44,
                key,
            )
            .map(|(address, _)| address),
            Self::Ed25519 | Self::Falcon512 | Self::Xmss | Self::Mayo2 => None,
        }
    }

    /// `key` as a person reads it. An Ed25519 key in base58, which is its
    /// address. An ML-DSA-44 key by the address it signs for itself
    /// ([`Self::key_address`]): to a person the key and its wallet at that
    /// address are one thing. Any other key by [`Self::key_hash`], all 32
    /// bytes in hex: base58 of 32 bytes would read as a Solana address,
    /// and SOL sent to it would be lost.
    pub fn show_key(self, key: &[u8]) -> String {
        match self {
            Self::Ed25519 => bs58::encode(key).into_string(),
            Self::MlDsa44 => match self.key_address(key) {
                Some(address) => address.to_string(),
                // Bytes that are no key have no address.
                None => hex::encode(Self::key_hash(key)),
            },
            Self::Falcon512 | Self::Xmss | Self::Mayo2 => hex::encode(Self::key_hash(key)),
        }
    }

    /// What [`Self::show_key`] shows, in a few words, for a label or a
    /// tooltip beside it.
    pub const fn shown_key_is(self) -> &'static str {
        match self {
            Self::Ed25519 => "Its address",
            Self::MlDsa44 => "The address its key signs for itself",
            Self::Falcon512 | Self::Xmss | Self::Mayo2 => "SHA-256 of its public key",
        }
    }

    pub(super) fn check_key(self, key: &[u8]) -> Result<(), VectorError> {
        if key.len() != self.key_len() {
            return Err(self.wrong_key(key));
        }
        Ok(())
    }

    /// `key` is one an account can be made for that its holder can sign
    /// for: an Ed25519 key is a point of large order in its one canonical
    /// encoding, and a Falcon-512 key prepares. The program stores any
    /// identity it is given and nothing checks it until the account signs,
    /// so an account made for any other key would be stranded.
    pub fn check_creatable(self, key: &[u8]) -> Result<(), VectorError> {
        self.check_key(key)?;
        let refused = VectorError::KeyRefused {
            scheme: self.label(),
        };
        match self {
            Self::Ed25519 => {
                let key: [u8; 32] = key.try_into().map_err(|_| self.wrong_key(key))?;
                // Each point of small order with either sign: the list has
                // both of a point whose x is not zero, and the other sign of
                // one whose x is zero is negative zero, an encoding the
                // verifier refuses.
                let mut unsigned = key;
                unsigned[31] &= 0x7f;
                if !Pubkey::new_from_array(key).is_on_curve()
                    || ed25519_y_not_reduced(&key)
                    || ED25519_SMALL_ORDER.contains(&key)
                    || ED25519_SMALL_ORDER.contains(&unsigned)
                {
                    return Err(refused);
                }
            }
            Self::Falcon512 => {
                initial_key(self, key).map_err(|_| refused)?;
            }
            // Any bytes of the length are a key: they unpack, and the
            // verifier prepares them. One no one can sign for comes only
            // from a paste.
            Self::MlDsa44 | Self::Xmss | Self::Mayo2 => {}
        }
        Ok(())
    }

    pub(super) fn wrong_key(self, key: &[u8]) -> VectorError {
        VectorError::KeyLength {
            scheme: self.label(),
            expected: self.key_len(),
            found: key.len(),
        }
    }

    /// `update` is what a `Verify` can carry for an account of this scheme:
    /// nothing, or a whole state (XMSS's next leaf). Whether the verifier
    /// takes it after a given signature (for XMSS the leaf after the one
    /// that signs) is the verifier's to check.
    pub(super) fn check_update(self, update: &[u8]) -> Result<(), VectorError> {
        match (self.is_stateful(), update.is_empty()) {
            (false, true) => Ok(()),
            (false, false) => Err(VectorError::KeepsItsKey {
                scheme: self.label(),
            }),
            (true, true) => Err(VectorError::NeedsNextKey {
                scheme: self.label(),
            }),
            (true, false) if update.len() == self.update_len() => Ok(()),
            (true, false) => Err(VectorError::UpdateLength {
                scheme: self.label(),
                expected: self.update_len(),
                found: update.len(),
            }),
        }
    }

    pub(super) fn check_signature(self, signature: &[u8]) -> Result<(), VectorError> {
        if signature.len() != self.signature_len() {
            return Err(VectorError::SignatureLength {
                scheme: self.label(),
                expected: self.signature_len(),
                found: signature.len(),
            });
        }
        Ok(())
    }
}

/// What the account of `key` under `scheme` is created with: what
/// `Initialize` is given, and what its seed and address are made from. The
/// key itself for Ed25519 and ML-DSA-44, the prepared key for Falcon-512,
/// and for XMSS leaf 0 and then the key.
///
/// Falcon-512's fails for bytes that are no key.
pub fn initial_key(scheme: SchemeId, key: &[u8]) -> Result<Vec<u8>, VectorError> {
    scheme.check_key(key)?;
    let wrong = || scheme.wrong_key(key);
    Ok(match scheme {
        SchemeId::Ed25519 | SchemeId::MlDsa44 | SchemeId::Mayo2 => key.to_vec(),
        SchemeId::Falcon512 => vector_falcon512::prepare(key.try_into().map_err(|_| wrong())?)
            .map_err(|_| VectorError::KeyRefused {
                scheme: scheme.label(),
            })?
            .to_vec(),
        SchemeId::Xmss => vector_xmss::identity(key.try_into().map_err(|_| wrong())?, 0).to_vec(),
    })
}

/// What the account of `key` under `scheme` stores once `Initialize` has
/// finished: its [`initial_key`], and what the verifier's `Expand` added to
/// it. ML-DSA-44's adds the key prepared for verifying, 20,544 bytes, and
/// MAYO-2's 119,712, which take a moment to compute; no other scheme adds
/// anything. For XMSS this is leaf 0 and the key, whose leaf every
/// `Advance` moves on.
pub fn stored_identity(scheme: SchemeId, key: &[u8]) -> Result<Vec<u8>, VectorError> {
    let mut identity = initial_key(scheme, key)?;
    if scheme == SchemeId::Mayo2 {
        let key =
            solana_mayo2::Mayo2Pubkey::try_from_slice(key).map_err(|_| scheme.wrong_key(key))?;
        // What the verifier's `Expand` returns, 1,024 bytes at a time, is
        // this, in this order.
        let prepared = solana_mayo2::Mayo2PreparedPubkey::new_boxed(key);
        identity.extend_from_slice(prepared.as_bytes());
    }
    if scheme == SchemeId::MlDsa44 {
        let key: &[u8; vector_mldsa44::PUBLIC_KEY_LEN] =
            key.try_into().map_err(|_| scheme.wrong_key(key))?;
        // What the verifier's `Expand` returns, a polynomial at a time and
        // then the key's hash, is this, in this order.
        let prepared =
            Box::new(solana_ml_dsa::ml_dsa_44::VerifyingKey::<false>::from_bytes(key).prepare());
        identity.extend_from_slice(prepared.as_bytes());
    }
    Ok(identity)
}

/// An identity [`stored_identity_shared`] made: its scheme, its key, and it.
type KeptIdentity = (SchemeId, Vec<u8>, std::sync::Arc<[u8]>);

/// Identities [`stored_identity_shared`] made last, newest at the end.
static IDENTITIES: std::sync::Mutex<Vec<KeptIdentity>> = std::sync::Mutex::new(Vec::new());

/// How many identities [`stored_identity_shared`] keeps: a MAYO-2 one is
/// about 120 KB.
const IDENTITIES_KEPT: usize = 8;

/// [`stored_identity`], made once for each key and shared after that: what
/// checking a signature against an ML-DSA-44 or MAYO-2 account needs, which
/// takes a moment to compute and would otherwise be made again each time a
/// transaction's signatures are counted. Only public keys and what is
/// computed from them are kept, the last [`IDENTITIES_KEPT`] of them, for
/// as long as the app runs.
pub fn stored_identity_shared(
    scheme: SchemeId,
    key: &[u8],
) -> Result<std::sync::Arc<[u8]>, VectorError> {
    let kept = |identities: &mut Vec<KeptIdentity>| {
        let at = identities
            .iter()
            .position(|(held, held_key, _)| *held == scheme && held_key == key)?;
        let found = identities.remove(at);
        let identity = found.2.clone();
        identities.push(found);
        Some(identity)
    };
    if let Some(identity) = IDENTITIES.lock().ok().as_deref_mut().and_then(kept) {
        return Ok(identity);
    }
    let identity: std::sync::Arc<[u8]> = stored_identity(scheme, key)?.into();
    if let Ok(mut identities) = IDENTITIES.lock() {
        if kept(&mut identities).is_none() {
            if identities.len() >= IDENTITIES_KEPT {
                identities.remove(0);
            }
            identities.push((scheme, key.to_vec(), identity.clone()));
        }
    }
    Ok(identity)
}

/// Bytes of an XMSS identity: the lowest leaf that may sign (u32 LE), then
/// the key.
pub const XMSS_IDENTITY_LEN: usize = 4 + vector_xmss::PUBLIC_KEY_LEN;

/// Bytes before the update in the `Verify` of an account with a state: the
/// number of updates (u8, always 1 here), then the update's offset in the
/// state and its length (u16 LE each).
pub const UPDATE_HEADER_LEN: usize = 1 + 2 + 2;

/// What an XMSS account of `key` holds when `next_leaf` is the lowest leaf
/// that may sign: `next_leaf (u32 LE) || key`. An account is created at
/// leaf 0, and a `Verify` whose signature is at leaf `n` moves it to
/// `n + 1`. Another key is another identity, which only `Migrate` gives.
pub fn xmss_next_key(key: &[u8], next_leaf: u32) -> Result<Vec<u8>, VectorError> {
    let key: &[u8; vector_xmss::PUBLIC_KEY_LEN] =
        key.try_into().map_err(|_| SchemeId::Xmss.wrong_key(key))?;
    Ok(vector_xmss::identity(key, next_leaf).to_vec())
}

/// The update an XMSS `Verify` carries when its signature is at leaf
/// `next_leaf - 1`: the next leaf, the account's whole state.
pub fn xmss_update(next_leaf: u32) -> [u8; 4] {
    next_leaf.to_le_bytes()
}

/// The leaf an XMSS `signature` was made with, which it carries in the
/// clear. `None` when it is not an XMSS signature's length.
pub fn xmss_signature_leaf(signature: &[u8]) -> Option<u32> {
    use solana_xmss::Signature;
    Signature::ref_from_bytes(signature)
        .ok()
        .map(Signature::leaf)
}

/// An XMSS identity read back into its key and the lowest leaf that may
/// sign: what an account holds.
pub fn split_xmss(identity: &[u8]) -> Option<(&[u8], u32)> {
    if identity.len() != SchemeId::Xmss.identity_len() {
        return None;
    }
    let (leaf, key) = identity.split_first_chunk::<4>()?;
    Some((key, u32::from_le_bytes(*leaf)))
}

/// What a `Migrate` to `key` of `scheme` names, and what the account holds
/// until that key's `Initialize` lands: `SHA256(verifier || initial key)`,
/// the [`seed`] an account of that key has.
pub fn commitment(scheme: SchemeId, key: &[u8]) -> Result<[u8; 32], VectorError> {
    Ok(seed(scheme, &initial_key(scheme, key)?))
}

/// What names an account for life: the SHA-256 of its verifier and the
/// key it was created with ([`initial_key`]). It is in the account's header
/// and in its address, and stays when the account moves to another key.
pub fn seed(scheme: SchemeId, initial_key: &[u8]) -> [u8; 32] {
    Sha256::new()
        .chain_update(scheme.verifier())
        .chain_update(initial_key)
        .finalize()
        .into()
}

/// What names a Vector account for life once the program's `Migrate` gave
/// it another key: the scheme and the key it was created with, as its holder
/// has it (for XMSS, the first key). Its address and seed are theirs.
pub type Origin<'a> = (SchemeId, &'a [u8]);

/// The account of `key` under `scheme`, in the Vector program at `program`.
/// `key` is as its holder has it. For XMSS that is the first
/// key, also after the account has moved on to another.
pub fn address(program: &Pubkey, scheme: SchemeId, key: &[u8]) -> Result<Pubkey, VectorError> {
    address_of_initial_key(program, scheme, &initial_key(scheme, key)?)
}

/// The account created with `initial_key` under `scheme`, in the Vector
/// program at `program`: [`address`] for one who has the initial key
/// already.
pub fn address_of_initial_key(
    program: &Pubkey,
    scheme: SchemeId,
    initial_key: &[u8],
) -> Result<Pubkey, VectorError> {
    if initial_key.len() != scheme.initial_key_len() {
        return Err(VectorError::KeyLength {
            scheme: scheme.label(),
            expected: scheme.initial_key_len(),
            found: initial_key.len(),
        });
    }
    Pubkey::try_find_program_address(&[VECTOR_SEED, &seed(scheme, initial_key)], program)
        .map(|(address, _)| address)
        .ok_or(VectorError::NoAddress)
}

/// The address a Vector wallet of `key` under `scheme` is known by: the
/// system PDA of its account. It belongs to the System program, so it holds
/// the wallet's SOL, pays rent and owns its token accounts like any wallet,
/// and every `Passthrough` the app builds signs as it. The account itself
/// keeps only the key and the nonce.
pub fn wallet_address(
    program: &Pubkey,
    scheme: SchemeId,
    key: &[u8],
) -> Result<Pubkey, VectorError> {
    let account = address(program, scheme, key)?;
    Ok(super::passthrough::system_pda_under(program, &account))
}

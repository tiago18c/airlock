//! The keys Vector accounts' messages are signed with, and the check of a
//! signature made anywhere. Which key signs for a wallet of this device is
//! in `vector_wallets`.
//!
//! Every signer of an advance signs the one message
//! ([`advance_message`](super::advance_message)), never bare: it signs
//! `"vector:" || message` ([`signed_message`]), and the schemes that sign a
//! fixed 32 bytes (XMSS) sign its SHA-256. A message that
//! starts with `vector:` is never signed for a site (`tx::site_message`),
//! and it is shorter than any Solana message, so a key that also pays fees
//! can never be made to sign a transaction with it.
//!
//! A signature is checked as each verifier program checks it ([`verify`]):
//! by the library the program links to verify, at the version it links,
//! with the program's own few rules around it written out here. Tests run
//! the programs' fixtures through it, and the flow tests give it and the
//! deployed program the same `Verify` and hold them to the same answer.

use super::scheme::SchemeId;
use super::xmss::XMSS_SALT_LEN;
use super::VectorError;
use crate::keys::signer::{KeypairSigner, WalletSigner};
use falcon_rust::falcon512::{self, SecretKey as FalconSecret};
use fips204::ml_dsa_44::PrivateKey as MlDsaPrivate;
use fips204::traits::{SerDes, Signer as MlDsaSigner};
use rand::RngCore;
use sha2::{Digest as _, Sha256};
use solana_program_error::ProgramError;
use solana_pubkey::Pubkey;
use solana_xmss::hazmat::{OneTime, SecretKey as XmssSecret};

/// What a key signs for the advance `message`: `"vector:" || message`, 39
/// bytes.
pub fn signed_message(message: &[u8; 32]) -> [u8; vector_interface::SIGNED_LEN] {
    vector_interface::signed(message)
}

/// What a scheme that signs a fixed 32 bytes signs for `digest`: the
/// SHA-256 of [`signed_message`].
fn hashed_message(digest: &[u8; 32]) -> [u8; 32] {
    Sha256::digest(signed_message(digest)).into()
}

/// Salts tried before a hash-based key gives up, as many as `hazmat` tries.
const SALT_TRIALS: usize = 4096;

/// What [`VectorSigner::recovery_salt`] hashes before the leaf. Changing it
/// changes every recovery signature, so two builds would sign one leaf twice.
const RECOVERY_SALT_TAG: &[u8] = b"Airlock XMSS recovery salt v1";

/// A key of one scheme that this device holds.
// The Ed25519 keypair is the largest variant left, a few hundred bytes, and
// a signer is made once per signature: boxing it would only change every
// place that makes one.
#[allow(clippy::large_enum_variant)]
pub enum VectorSigner {
    Ed25519(KeypairSigner),
    // The post-quantum and hash-based keys are kilobytes each, so they are
    // boxed and the enum stays the size of the small ones.
    MlDsa44(Box<MlDsaPrivate>),
    Falcon512(Box<FalconSecret>),
    Xmss(Box<XmssSecret>),
    /// The 24-byte compact secret key, and the public key made from it once:
    /// making it again is the whole key generation.
    Mayo2(Box<(mayo2::SecretKey, mayo2::PublicKey)>),
}

impl VectorSigner {
    pub fn scheme(&self) -> SchemeId {
        match self {
            Self::Ed25519(_) => SchemeId::Ed25519,
            Self::MlDsa44(_) => SchemeId::MlDsa44,
            Self::Falcon512(_) => SchemeId::Falcon512,
            Self::Xmss(_) => SchemeId::Xmss,
            Self::Mayo2(_) => SchemeId::Mayo2,
        }
    }

    /// The public key that verifies this signer's signatures, as its holder
    /// has it (not the identity an account stores: see
    /// [`stored_identity`](super::stored_identity)).
    pub fn key(&self) -> Vec<u8> {
        match self {
            Self::Ed25519(signer) => signer.pubkey().to_bytes().to_vec(),
            Self::MlDsa44(key) => key.get_public_key().into_bytes().to_vec(),
            Self::Falcon512(key) => falcon512::PublicKey::from_secret_key(key).to_bytes(),
            Self::Xmss(key) => key.verifying_key().to_bytes().to_vec(),
            Self::Mayo2(key) => key.1.as_bytes().to_vec(),
        }
    }

    /// A signature over `digest`, as long as the scheme's.
    ///
    /// XMSS needs a reserved leaf: use [`Self::sign_leaf`].
    pub fn sign(&self, digest: &[u8; 32]) -> Result<Vec<u8>, VectorError> {
        let failed = || VectorError::SigningFailed {
            scheme: self.scheme().label(),
        };
        match self {
            Self::Ed25519(signer) => signer
                .try_sign_message(&signed_message(digest))
                .map(|signature| signature.as_ref().to_vec())
                .map_err(|_| failed()),
            Self::MlDsa44(key) => {
                // Empty NIST context: what solana-ml-dsa verifies.
                let signature = key
                    .try_sign(&signed_message(digest), &[])
                    .map_err(|_| failed())?;
                Ok(signature.to_vec())
            }
            Self::Falcon512(key) => {
                let mut signature = falcon512::sign(&signed_message(digest), key).to_bytes();
                // falcon-rust writes 0x59; the on-chain verifier wants 0x39.
                if signature.len() < SchemeId::Falcon512.signature_len() {
                    signature.resize(SchemeId::Falcon512.signature_len(), 0);
                }
                signature[0] = 0x39;
                Ok(signature)
            }
            // The salt's randomizer from the OS, as the specification
            // recommends: a stateless key needs nothing remembered.
            Self::Mayo2(key) => Ok(
                mayo2::sign(&key.0, &signed_message(digest), rand::rngs::OsRng)
                    .as_ref()
                    .to_vec(),
            ),
            Self::Xmss(_) => Err(VectorError::CannotSign {
                scheme: self.scheme().label(),
            }),
        }
    }

    /// An XMSS signature at a leaf already reserved for this digest.
    pub fn sign_leaf(&self, leaf: u32, digest: &[u8; 32]) -> Result<Vec<u8>, VectorError> {
        let failed = || VectorError::SigningFailed {
            scheme: self.scheme().label(),
        };
        match self {
            Self::Xmss(key) => {
                let signature = key
                    .sign_at(leaf, &hashed_message(digest), os_fill)
                    .map_err(|_| failed())?;
                Ok(signature.to_bytes().to_vec())
            }
            Self::Ed25519(_) | Self::MlDsa44(_) | Self::Falcon512(_) | Self::Mayo2(_) => {
                self.sign(digest)
            }
        }
    }

    /// A salt this hash-based key accepts for `digest` at `leaf`: one whose
    /// encoding meets the scheme's target sum, drawn from the OS the way
    /// `hazmat` draws one. What it signs to test a salt stays here.
    pub fn accepted_salt(
        &self,
        leaf: u32,
        digest: &[u8; 32],
    ) -> Result<[u8; XMSS_SALT_LEN], VectorError> {
        self.accepted_salt_signed(leaf, digest)
            .map(|(salt, _)| salt)
    }

    /// [`Self::accepted_salt`], with the signature it makes: the one
    /// [`Self::sign_leaf_with_salt`] makes again with that salt.
    pub fn accepted_salt_signed(
        &self,
        leaf: u32,
        digest: &[u8; 32],
    ) -> Result<([u8; XMSS_SALT_LEN], Vec<u8>), VectorError> {
        if !self.scheme().is_stateful() {
            return Err(VectorError::SigningFailed {
                scheme: self.scheme().label(),
            });
        }
        for _ in 0..SALT_TRIALS {
            let mut salt = [0u8; XMSS_SALT_LEN];
            rand::rngs::OsRng.fill_bytes(&mut salt);
            if let Ok(signature) = self.sign_leaf_with_salt(leaf, digest, &salt) {
                return Ok((salt, signature));
            }
        }
        Err(VectorError::SigningFailed {
            scheme: self.scheme().label(),
        })
    }

    /// The salt a wallet restored from its recovery phrase signs `digest`
    /// with at `leaf`: made from the key's `seed`, the leaf and the digest,
    /// so that the same phrase typed in again on another device signs the
    /// same digest with the same salt, and so makes the same signature. A
    /// salt from the OS would make a second, different signature with the
    /// same leaf, which gives the key away.
    ///
    /// The first of a numbered run of candidates whose encoding meets the
    /// scheme's target sum, as [`Self::accepted_salt`] takes the first of a
    /// random run.
    pub fn recovery_salt(
        &self,
        seed: &[u8],
        leaf: u32,
        digest: &[u8; 32],
    ) -> Result<[u8; XMSS_SALT_LEN], VectorError> {
        use hmac::{Hmac, KeyInit, Mac};
        let failed = || VectorError::SigningFailed {
            scheme: self.scheme().label(),
        };
        if !self.scheme().is_stateful() {
            return Err(failed());
        }
        for trial in 0..SALT_TRIALS as u32 {
            let mut mac = <Hmac<sha2::Sha512>>::new_from_slice(seed).map_err(|_| failed())?;
            mac.update(RECOVERY_SALT_TAG);
            mac.update(&leaf.to_le_bytes());
            mac.update(digest);
            mac.update(&trial.to_le_bytes());
            let made = mac.finalize().into_bytes();
            let mut salt = [0u8; XMSS_SALT_LEN];
            salt.copy_from_slice(&made[..XMSS_SALT_LEN]);
            if self.sign_leaf_with_salt(leaf, digest, &salt).is_ok() {
                return Ok(salt);
            }
        }
        Err(failed())
    }

    /// Reproduce a hash-based signature with a salt from a previous attempt.
    pub fn sign_leaf_with_salt(
        &self,
        leaf: u32,
        digest: &[u8; 32],
        salt: &[u8; XMSS_SALT_LEN],
    ) -> Result<Vec<u8>, VectorError> {
        let failed = || VectorError::SigningFailed {
            scheme: self.scheme().label(),
        };
        match self {
            Self::Xmss(key) => {
                let signature = key
                    .sign_at_with_salt(leaf, &hashed_message(digest), salt)
                    .ok_or_else(failed)?;
                Ok(signature.to_bytes().to_vec())
            }
            Self::Ed25519(_) | Self::MlDsa44(_) | Self::Falcon512(_) | Self::Mayo2(_) => {
                self.sign(digest)
            }
        }
    }
}

/// A key this device holds for the Vector account at `account`.
pub struct VectorKey {
    pub account: Pubkey,
    pub signer: VectorSigner,
    /// The leaf reserved for an XMSS signature. Required when signing with
    /// one.
    pub leaf: Option<u32>,
    /// The salt to sign with: one from a prior attempt at the same digest,
    /// or one made from a restored key's seed.
    pub salt: Option<[u8; XMSS_SALT_LEN]>,
    /// The digest `leaf` and `salt` were recorded for. An XMSS key signs no
    /// other with them: one leaf over a second digest gives the key away.
    pub reserved_for: Option<[u8; 32]>,
    /// The key this device made for the account to rotate into, and holds
    /// the secret of, as its holder has it (41 bytes). A `Verify` that
    /// hands the account to any other key is not signed. For XMSS the
    /// `Verify` names it at leaf 0 ([`xmss_next_key`](super::xmss_next_key)).
    pub next_key: Option<Vec<u8>>,
}

/// Salts straight from the OS, not a generator seeded from it once: a
/// process forked or a VM restored from a snapshot would repeat a seeded
/// one, and a hash-based key signing one leaf under two salts gives it away.
fn os_fill(buf: &mut [u8]) -> Result<(), solana_xmss::SigningError> {
    rand::rngs::OsRng.fill_bytes(buf);
    Ok(())
}

/// `signature` is a signature of the account that holds `identity`, of
/// `scheme`, over the advance `message`, naming `next_key` for it to hold
/// next (empty for a scheme whose key never changes): what its `Verify`
/// checks on chain ([`verifier_check`]).
///
/// `identity` is what the account stores now
/// ([`VectorAccount::identity`](super::VectorAccount::identity)), or
/// [`stored_identity`](super::stored_identity) of the key as its holder has
/// it. For XMSS it carries the lowest leaf that may sign, which the check
/// holds the signature's leaf to: [`xmss_next_key`](super::xmss_next_key) of
/// the key and that leaf, or leaf 0 to check the signature alone.
pub fn verify(
    scheme: SchemeId,
    identity: &[u8],
    message: &[u8; 32],
    next_key: &[u8],
    signature: &[u8],
) -> Result<(), VectorError> {
    if identity.len() != scheme.identity_len() {
        return Err(VectorError::KeyLength {
            scheme: scheme.label(),
            expected: scheme.identity_len(),
            found: identity.len(),
        });
    }
    scheme.check_next_key(next_key)?;
    scheme.check_signature(signature)?;
    verifier_check(
        scheme,
        identity,
        message,
        &super::verify_data(next_key, signature),
    )
    .map_err(|error| refusal(scheme, error))
}

/// What the verifier program of `scheme` answers a `Verify` whose data is
/// `data`, on `message`, for an account that stores `identity`: what the
/// program runs, step for step.
///
/// The data is read as `vector_interface` reads it for the program
/// ([`Entry::parse`](vector_interface::Entry::parse)), and the identity as
/// the program reads it from the account: in place, where the account's
/// alignment puts it. Then each program's own `verify` ([`check_ed25519`],
/// [`check_falcon512`], [`check_mldsa44`], [`check_xmss`],
/// [`check_mayo2`]): the program's
/// rules around the library it links, which is linked here at the same
/// version. [`verify`] puts the app's own checks and words in front of it.
pub fn verifier_check(
    scheme: SchemeId,
    identity: &[u8],
    message: &[u8; 32],
    data: &[u8],
) -> Result<(), ProgramError> {
    let entry = vector_interface::Entry::parse(message, data, identity.len())
        .ok_or(ProgramError::InvalidInstructionData)?;
    let identity = AccountBytes::new(identity);
    let identity = identity.as_slice();
    match scheme {
        SchemeId::Ed25519 => check_ed25519(identity, &entry),
        SchemeId::Falcon512 => check_falcon512(identity, &entry),
        SchemeId::MlDsa44 => check_mldsa44(identity, &entry),
        SchemeId::Xmss => check_xmss(identity, &entry),
        SchemeId::Mayo2 => check_mayo2(identity, &entry),
    }
}

/// A copy of an account's identity at the alignment the program reads it
/// at: account data starts at a multiple of 8, and the identity 112 bytes
/// in. Falcon-512's, ML-DSA-44's and MAYO-2's keys are read in place, as
/// 16-, 32- and 64-bit words, and refuse bytes that are not aligned for
/// them.
struct AccountBytes {
    buffer: Vec<u8>,
    start: usize,
    len: usize,
}

impl AccountBytes {
    const ALIGN: usize = 8;

    fn new(bytes: &[u8]) -> Self {
        let mut buffer = vec![0u8; bytes.len() + Self::ALIGN];
        let start = buffer.as_ptr().align_offset(Self::ALIGN);
        buffer[start..start + bytes.len()].copy_from_slice(bytes);
        Self {
            buffer,
            start,
            len: bytes.len(),
        }
    }

    fn as_slice(&self) -> &[u8] {
        &self.buffer[self.start..self.start + self.len]
    }
}

/// The Ed25519 verifier's `verify` (`vector-ed25519`, `program/src/lib.rs`):
/// the identity is the 32-byte key, which never changes; a signature is 64
/// bytes over [`signed_message`], checked strictly by `brine-ed25519`.
pub fn check_ed25519(identity: &[u8], entry: &vector_interface::Entry) -> Result<(), ProgramError> {
    // The key never changes.
    if entry.next_key.is_some() {
        return Err(ProgramError::InvalidInstructionData);
    }
    let key: &[u8; vector_ed25519::IDENTITY_LEN] = identity
        .try_into()
        .map_err(|_| ProgramError::InvalidAccountData)?;
    let signature: &[u8; vector_ed25519::SIGNATURE_LEN] = entry
        .signature
        .try_into()
        .map_err(|_| ProgramError::InvalidInstructionData)?;
    brine_ed25519::verify_strict(
        &Pubkey::new_from_array(*key),
        signature,
        &[&signed_message(entry.message)],
    )
    .map_err(|_| ProgramError::MissingRequiredSignature)
}

/// The Falcon-512 verifier's `verify` (`vector-falcon512`,
/// `program/src/lib.rs`): the identity is the prepared key, every
/// coefficient in range, which never changes; a signature is the compressed
/// form padded to 666 bytes, over [`signed_message`].
pub fn check_falcon512(
    identity: &[u8],
    entry: &vector_interface::Entry,
) -> Result<(), ProgramError> {
    use solana_falcon512::{Falcon512PreparedPubkey, Falcon512Signature};
    // The key never changes.
    if entry.next_key.is_some() {
        return Err(ProgramError::InvalidInstructionData);
    }
    let key = Falcon512PreparedPubkey::<false>::try_from_slice(identity)
        .map_err(|_| ProgramError::InvalidAccountData)?;
    let signature = Falcon512Signature::try_from_slice(entry.signature)
        .map_err(|_| ProgramError::InvalidInstructionData)?;
    if signature.verify_with_prepared(&signed_message(entry.message), key) {
        Ok(())
    } else {
        Err(ProgramError::MissingRequiredSignature)
    }
}

/// The ML-DSA-44 verifier's `verify` (`vector-mldsa44`, `program/src/lib.rs`):
/// the identity is the 1,312-byte key and then the key prepared, read after
/// it; the key never changes; a signature is 2,420 bytes over
/// [`signed_message`], with an empty context.
pub fn check_mldsa44(identity: &[u8], entry: &vector_interface::Entry) -> Result<(), ProgramError> {
    use solana_ml_dsa::ml_dsa_44::{PreparedVerifyingKey, Signature};
    // The key never changes.
    if entry.next_key.is_some() {
        return Err(ProgramError::InvalidInstructionData);
    }
    let key = identity
        .get(vector_mldsa44::PUBLIC_KEY_LEN..)
        .and_then(|prepared| PreparedVerifyingKey::<false>::ref_from_bytes(prepared).ok())
        .ok_or(ProgramError::InvalidAccountData)?;
    let signature = Signature::ref_from_bytes(entry.signature)
        .map_err(|_| ProgramError::InvalidInstructionData)?;
    key.verify(&signed_message(entry.message), signature)
        .map_err(|_| ProgramError::MissingRequiredSignature)
}

/// The MAYO-2 verifier's `verify` (`vector-mayo2`, `program/src/lib.rs`):
/// the identity is the 2,928-byte public key and then the 119,712-byte
/// prepared key `solana-mayo2` reads in place, as 64-bit words, after it;
/// the key never changes; a signature is 239 bytes over [`signed_message`].
pub fn check_mayo2(identity: &[u8], entry: &vector_interface::Entry) -> Result<(), ProgramError> {
    use solana_mayo2::{Mayo2PreparedPubkey, Mayo2Signature};
    // The key never changes.
    if entry.next_key.is_some() {
        return Err(ProgramError::InvalidInstructionData);
    }
    let key = identity
        .get(vector_mayo2::PUBLIC_KEY_LEN..)
        .and_then(|prepared| Mayo2PreparedPubkey::try_from_slice(prepared).ok())
        .ok_or(ProgramError::InvalidAccountData)?;
    let signature = Mayo2Signature::try_from_slice(entry.signature)
        .map_err(|_| ProgramError::InvalidInstructionData)?;
    if signature.verify_with_prepared(&signed_message(entry.message), key) {
        Ok(())
    } else {
        Err(ProgramError::MissingRequiredSignature)
    }
}

/// The XMSS verifier's `verify` (`vector-xmss`, `program/src/lib.rs`): the
/// identity is the key and the lowest leaf that may sign (u32 LE). The
/// signature's leaf is no lower; the key signed the SHA-256 of
/// [`signed_message`]; and the next identity is the same key at the leaf
/// after the signature's, or another key at 0, inside the tree.
pub fn check_xmss(identity: &[u8], entry: &vector_interface::Entry) -> Result<(), ProgramError> {
    use solana_xmss::{Signature, VerifyingKey, LEAVES};
    use vector_xmss::XmssError;
    let (key, next_leaf) = identity
        .split_last_chunk::<4>()
        .ok_or(ProgramError::InvalidAccountData)?;
    let signature = Signature::ref_from_bytes(entry.signature)
        .map_err(|_| ProgramError::InvalidInstructionData)?;
    if signature.leaf() < u32::from_le_bytes(*next_leaf) {
        return Err(XmssError::LeafUsed.into());
    }
    VerifyingKey::ref_from_bytes(key)
        .map_err(|_| ProgramError::InvalidAccountData)?
        .verify(
            &solana_nostd_sha256::hash(&signed_message(entry.message)),
            signature,
        )
        .map_err(|_| ProgramError::MissingRequiredSignature)?;

    // The next leaf always moves: there is always a next identity.
    let (next_key, next) = entry
        .next_key
        .and_then(|next_key| next_key.split_last_chunk::<4>())
        .ok_or(ProgramError::InvalidInstructionData)?;
    // This key moves to its next leaf; another starts at its first.
    let expected = if next_key == key {
        signature.leaf() + 1
    } else {
        0
    };
    if expected >= LEAVES {
        return Err(XmssError::TreeExhausted.into());
    }
    if u32::from_le_bytes(*next) != expected {
        return Err(ProgramError::InvalidInstructionData);
    }
    Ok(())
}

/// What a verifier's error means, by the scheme that raised it.
fn refusal(scheme: SchemeId, error: ProgramError) -> VectorError {
    let label = scheme.label();
    // The verifiers' own codes.
    let own = |code: u32| match scheme {
        SchemeId::Xmss => match code {
            0 => Some(VectorError::LeafUsed),
            1 => Some(VectorError::TreeExhausted),
            _ => None,
        },
        SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Mayo2 => None,
    };
    match error {
        ProgramError::Custom(code) => {
            own(code).unwrap_or(VectorError::DoesNotVerify { scheme: label })
        }
        ProgramError::InvalidAccountData => VectorError::BadIdentity { scheme: label },
        // A stateful verifier checks the next key after the signature.
        ProgramError::InvalidInstructionData if scheme.is_stateful() => {
            VectorError::BadNextKey { scheme: label }
        }
        _ => VectorError::DoesNotVerify { scheme: label },
    }
}

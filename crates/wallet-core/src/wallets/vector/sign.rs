//! The keys Vector accounts' messages are signed with, and the check of a
//! signature made anywhere. Which key signs for a wallet of this device is
//! in `vector_wallets`.
//!
//! Every signer of an advance signs the one message
//! ([`advance_message`](super::advance_message)), never bare: it signs
//! `"vector:" || message` ([`signed_message`]), and the schemes that sign a
//! fixed 32 bytes (Winternitz, XMSS) sign its SHA-256. A message that
//! starts with `vector:` is never signed for a site (`tx::site_message`),
//! and it is shorter than any Solana message, so a key that also pays fees
//! can never be made to sign a transaction with it.
//!
//! A signature is checked by the verifier programs' own `verify`, linked as
//! libraries: the code the chain runs, on the identity the account stores.

use super::scheme::SchemeId;
use super::xmss::XMSS_SALT_LEN;
use super::VectorError;
use crate::keys::signer::{KeypairSigner, WalletSigner};
use falcon_rust::falcon512::{self, SecretKey as FalconSecret};
use fips204::ml_dsa_44::PrivateKey as MlDsaPrivate;
use fips204::traits::{SerDes, Signer as MlDsaSigner};
use rand::RngCore;
use sha2::{Digest as _, Sha256};
use solana_pubkey::Pubkey;
use solana_winternitz::hazmat::OneTime;
use solana_winternitz::hazmat::SecretKey as WinternitzSecret;
use solana_xmss::hazmat::SecretKey as XmssSecret;

/// What a key signs for the advance `message`: `"vector:" || message`, 39
/// bytes.
pub fn signed_message(message: &[u8; 32]) -> [u8; vector_core::SIGNED_LEN] {
    vector_core::signed(message)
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
    Winternitz(Box<WinternitzSecret>),
    Xmss(Box<XmssSecret>),
}

impl VectorSigner {
    pub fn scheme(&self) -> SchemeId {
        match self {
            Self::Ed25519(_) => SchemeId::Ed25519,
            Self::MlDsa44(_) => SchemeId::MlDsa44,
            Self::Falcon512(_) => SchemeId::Falcon512,
            Self::Winternitz(_) => SchemeId::Winternitz,
            Self::Xmss(_) => SchemeId::Xmss,
        }
    }

    /// The public key that verifies this signer's signatures, as its holder
    /// has it (not the identity an account stores: see
    /// [`identity`](super::identity)).
    pub fn key(&self) -> Vec<u8> {
        match self {
            Self::Ed25519(signer) => signer.pubkey().to_bytes().to_vec(),
            Self::MlDsa44(key) => key.get_public_key().into_bytes().to_vec(),
            Self::Falcon512(key) => falcon512::PublicKey::from_secret_key(key).to_bytes(),
            Self::Winternitz(key) => key.verifying_key().to_bytes().to_vec(),
            Self::Xmss(key) => key.verifying_key().to_bytes().to_vec(),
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
            Self::Winternitz(_) | Self::Xmss(_) => Err(VectorError::CannotSign {
                scheme: self.scheme().label(),
            }),
        }
    }

    /// An XMSS or Winternitz signature at a leaf already reserved for this
    /// digest. Winternitz has one leaf (0).
    pub fn sign_leaf(&self, leaf: u32, digest: &[u8; 32]) -> Result<Vec<u8>, VectorError> {
        let failed = || VectorError::SigningFailed {
            scheme: self.scheme().label(),
        };
        match self {
            Self::Winternitz(key) => {
                let signature = key
                    .sign_at(leaf, &hashed_message(digest), os_fill)
                    .map_err(|_| failed())?;
                Ok(signature.to_bytes().to_vec())
            }
            Self::Xmss(key) => {
                let signature = key
                    .sign_at(leaf, &hashed_message(digest), os_fill)
                    .map_err(|_| failed())?;
                Ok(signature.to_bytes().to_vec())
            }
            Self::Ed25519(_) | Self::MlDsa44(_) | Self::Falcon512(_) => self.sign(digest),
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
        if !self.scheme().is_stateful() {
            return Err(VectorError::SigningFailed {
                scheme: self.scheme().label(),
            });
        }
        for _ in 0..SALT_TRIALS {
            let mut salt = [0u8; XMSS_SALT_LEN];
            rand::rngs::OsRng.fill_bytes(&mut salt);
            if self.sign_leaf_with_salt(leaf, digest, &salt).is_ok() {
                return Ok(salt);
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
        use hmac::{Hmac, Mac};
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
            Self::Winternitz(key) => {
                let signature = key
                    .sign_at_with_salt(leaf, &hashed_message(digest), salt)
                    .ok_or_else(failed)?;
                Ok(signature.to_bytes().to_vec())
            }
            Self::Xmss(key) => {
                let signature = key
                    .sign_at_with_salt(leaf, &hashed_message(digest), salt)
                    .ok_or_else(failed)?;
                Ok(signature.to_bytes().to_vec())
            }
            Self::Ed25519(_) | Self::MlDsa44(_) | Self::Falcon512(_) => self.sign(digest),
        }
    }
}

/// A key this device holds for the Vector account at `account`.
pub struct VectorKey {
    pub account: Pubkey,
    pub signer: VectorSigner,
    /// The leaf reserved for a hash-based signature: XMSS's next leaf, or
    /// Winternitz's only one. Required when signing with either.
    pub leaf: Option<u32>,
    /// The salt to sign with: one recorded before signing (Winternitz), or
    /// from a prior attempt at the same digest (XMSS).
    pub salt: Option<[u8; XMSS_SALT_LEN]>,
    /// The digest `leaf` and `salt` were recorded for. A hash-based key
    /// signs no other with them: a Winternitz key's one digest, or an XMSS
    /// leaf, over a second digest gives the key away.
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
fn os_fill(buf: &mut [u8]) -> Result<(), solana_winternitz::SigningError> {
    rand::rngs::OsRng.fill_bytes(buf);
    Ok(())
}

/// `signature` is a signature of the account that holds `identity`, of
/// `scheme`, over the advance `message`, naming `next_key` for it to hold
/// next (empty for a scheme whose key never changes): what its `Verify`
/// checks on chain, by the verifier program's own code.
///
/// `identity` is what the account stores now
/// ([`VectorAccount::identity`](super::VectorAccount::identity)), or
/// [`identity`](super::identity) of the key as its holder has it. For XMSS
/// it carries the lowest leaf that may sign, which the check holds the
/// signature's leaf to: [`xmss_next_key`](super::xmss_next_key) of the key
/// and that leaf, or leaf 0 to check the signature alone.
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
    let entry = vector_verifier::Entry {
        message,
        next_key: (!next_key.is_empty()).then_some(next_key),
        signature,
    };
    let checked = match scheme {
        SchemeId::Ed25519 => vector_ed25519::verify(identity, &entry),
        SchemeId::Falcon512 => vector_falcon512::verify(identity, &entry),
        SchemeId::MlDsa44 => vector_mldsa44::verify(identity, &entry),
        SchemeId::Winternitz => vector_winternitz::verify(identity, &entry),
        SchemeId::Xmss => vector_xmss::verify(identity, &entry),
    };
    checked.map_err(|error| refusal(scheme, error))
}

/// What a verifier's error means, by the scheme that raised it.
fn refusal(scheme: SchemeId, error: solana_program_error::ProgramError) -> VectorError {
    use solana_program_error::ProgramError;
    let label = scheme.label();
    // The verifiers' own codes.
    let own = |code: u32| match scheme {
        SchemeId::Winternitz => (code == 0).then_some(VectorError::NextKeyIsCurrent),
        SchemeId::Xmss => match code {
            0 => Some(VectorError::LeafUsed),
            1 => Some(VectorError::TreeExhausted),
            _ => None,
        },
        SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 => None,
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

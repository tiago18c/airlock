//! Typed signatures: the entries of a v2 transaction's `Signatures` field,
//! and the check a validator makes of one.
//!
//! ```text
//! struct TypedSignature {
//!     scheme: u8,
//!     bump: [u8; BUMP_LEN],
//!     public_key: [u8; PK_LEN],
//!     signature: [u8; SIG_LEN],
//! }
//! ```

use fips204::ml_dsa_44;
use fips204::traits::{SerDes, Verifier};
use solana_address::Address;
use solana_signature::Signature;

use crate::address::{create_typed_signer_address, find_typed_signer_address};
use crate::{Error, SignatureScheme};

/// The bytes of an ML-DSA-44 public key.
pub const ML_DSA_44_PUBLIC_KEY_LEN: usize = 1312;
/// The bytes of an ML-DSA-44 signature.
pub const ML_DSA_44_SIGNATURE_LEN: usize = 2420;

/// What an ML-DSA-44 entry carries after its scheme byte.
#[derive(Clone, PartialEq, Eq)]
pub struct MlDsa44Signature {
    /// The bump of the signer's typed signer address.
    pub bump: u8,
    /// The signer's public key.
    pub public_key: [u8; ML_DSA_44_PUBLIC_KEY_LEN],
    /// The signature over the message. All zero until signed.
    pub signature: [u8; ML_DSA_44_SIGNATURE_LEN],
}

impl core::fmt::Debug for MlDsa44Signature {
    // Kilobytes of numbers say nothing: the address names the key.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("MlDsa44Signature")
            .field("bump", &self.bump)
            .field(
                "address",
                &create_typed_signer_address(SignatureScheme::MlDsa44, &self.public_key, self.bump)
                    .ok(),
            )
            .field("signed", &self.signature.iter().any(|byte| *byte != 0))
            .finish()
    }
}

/// One entry of a v2 transaction's `Signatures`.
///
/// An entry that is not signed yet holds everything but the signature, whose
/// bytes are zero, as an unsigned v1 transaction holds 64 zero bytes. The
/// scheme, and for ML-DSA-44 the bump and public key, are there from the
/// start: they fix the entry's length, and so the transaction's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypedSignature {
    /// Scheme `0x00`: the 64-byte signature alone.
    Ed25519(Signature),
    /// Scheme `0x01`. Boxed: it is 3,733 bytes.
    MlDsa44(Box<MlDsa44Signature>),
}

impl Default for TypedSignature {
    /// An unsigned Ed25519 entry, as `Signature::default()` is in v1.
    fn default() -> Self {
        Self::Ed25519(Signature::default())
    }
}

impl From<Signature> for TypedSignature {
    fn from(signature: Signature) -> Self {
        Self::Ed25519(signature)
    }
}

impl TypedSignature {
    /// An ML-DSA-44 entry of `public_key` at `bump`. Whether the bump gives
    /// an address at all is not checked here: [`Self::typed_signer_address`]
    /// does.
    pub fn new_ml_dsa_44(
        bump: u8,
        public_key: [u8; ML_DSA_44_PUBLIC_KEY_LEN],
        signature: [u8; ML_DSA_44_SIGNATURE_LEN],
    ) -> Self {
        Self::MlDsa44(Box::new(MlDsa44Signature {
            bump,
            public_key,
            signature,
        }))
    }

    /// The entry's scheme.
    pub fn scheme(&self) -> SignatureScheme {
        match self {
            Self::Ed25519(_) => SignatureScheme::Ed25519,
            Self::MlDsa44(_) => SignatureScheme::MlDsa44,
        }
    }

    /// The bump, for a scheme that has one.
    pub fn bump(&self) -> Option<u8> {
        match self {
            Self::Ed25519(_) => None,
            Self::MlDsa44(entry) => Some(entry.bump),
        }
    }

    /// The inline public key. Empty for Ed25519, whose key is the signer's
    /// address in the message.
    pub fn public_key(&self) -> &[u8] {
        match self {
            Self::Ed25519(_) => &[],
            Self::MlDsa44(entry) => &entry.public_key,
        }
    }

    /// The signature bytes.
    pub fn signature(&self) -> &[u8] {
        match self {
            Self::Ed25519(signature) => signature.as_ref(),
            Self::MlDsa44(entry) => &entry.signature,
        }
    }

    /// False while the signature bytes are all zero, which is how an entry
    /// waiting for its signer is written. A signed entry need not be a valid
    /// one: [`Self::verify`] says that.
    pub fn is_signed(&self) -> bool {
        self.signature().iter().any(|byte| *byte != 0)
    }

    /// This entry with its signature zeroed: what the signer has yet to fill.
    pub fn to_unsigned(&self) -> Self {
        match self {
            Self::Ed25519(_) => Self::default(),
            Self::MlDsa44(entry) => {
                Self::new_ml_dsa_44(entry.bump, entry.public_key, [0; ML_DSA_44_SIGNATURE_LEN])
            }
        }
    }

    /// The address the entry's scheme, bump and public key derive: the only
    /// signer this entry can be for. `None` for Ed25519, which carries no
    /// key, and an error when the bump gives a point of the curve.
    pub fn typed_signer_address(&self) -> Option<Result<Address, Error>> {
        match self {
            Self::Ed25519(_) => None,
            Self::MlDsa44(entry) => Some(create_typed_signer_address(
                SignatureScheme::MlDsa44,
                &entry.public_key,
                entry.bump,
            )),
        }
    }

    /// The bytes of the entry on the wire.
    pub fn encoded_len(&self) -> usize {
        self.scheme().entry_len()
    }

    /// Appends the entry as it is on the wire: scheme, bump, public key,
    /// signature.
    pub fn write_to(&self, out: &mut Vec<u8>) {
        out.push(self.scheme().id());
        match self {
            Self::Ed25519(signature) => out.extend_from_slice(signature.as_ref()),
            Self::MlDsa44(entry) => {
                out.push(entry.bump);
                out.extend_from_slice(&entry.public_key);
                out.extend_from_slice(&entry.signature);
            }
        }
    }

    /// The entry as it is on the wire.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.encoded_len());
        self.write_to(&mut out);
        out
    }

    /// Reads the entry `bytes` begins with, and says how many bytes it took.
    /// Fails on an unknown scheme, and on bytes shorter than the scheme's
    /// entry ([`Error::SignaturesTruncated`], at index 0).
    pub fn read_from(bytes: &[u8]) -> Result<(Self, usize), Error> {
        let scheme = match bytes.first() {
            Some(id) => SignatureScheme::try_from(*id)?,
            None => return Err(Error::SignaturesTruncated(0)),
        };
        let len = scheme.entry_len();
        let body = bytes.get(1..len).ok_or(Error::SignaturesTruncated(0))?;
        let (bump, rest) = body.split_at(scheme.bump_len());
        let (public_key, signature) = rest.split_at(scheme.public_key_len());
        Ok((Self::from_parts(scheme, bump, public_key, signature)?, len))
    }

    /// An entry from its three fields, each of its scheme's length.
    pub fn from_parts(
        scheme: SignatureScheme,
        bump: &[u8],
        public_key: &[u8],
        signature: &[u8],
    ) -> Result<Self, Error> {
        if bump.len() != scheme.bump_len() {
            return Err(Error::InvalidLength("bump"));
        }
        if public_key.len() != scheme.public_key_len() {
            return Err(Error::InvalidLength("public key"));
        }
        if signature.len() != scheme.signature_len() {
            return Err(Error::InvalidLength("signature"));
        }
        let wrong = |what| move |_| Error::InvalidLength(what);
        Ok(match scheme {
            SignatureScheme::Ed25519 => Self::Ed25519(Signature::from(
                <[u8; 64]>::try_from(signature).map_err(wrong("signature"))?,
            )),
            SignatureScheme::MlDsa44 => Self::new_ml_dsa_44(
                bump[0],
                public_key.try_into().map_err(wrong("public key"))?,
                signature.try_into().map_err(wrong("signature"))?,
            ),
        })
    }

    /// Whether this entry authorizes `address` for `message`, as
    /// [`verify_typed_signature`] decides it.
    pub fn verify(&self, address: &Address, message: &[u8]) -> bool {
        let bump = self.bump();
        verify_typed_signature(
            self.scheme(),
            bump.as_slice(),
            self.public_key(),
            self.signature(),
            address,
            message,
        )
    }
}

/// The signature verification of SIMD-0759, for one entry: whether the entry
/// made of `scheme`, `bump`, `public_key` and `signature` authorizes
/// `address`, the entry's signer in the message, for `message`, the bytes of
/// the transaction before its signatures.
///
/// - Scheme `0x00`: the Ed25519 signature verifies with `address` as the
///   public key, by the strict rules v1 is verified with.
/// - Any other scheme: the typed signer address derived from `scheme`, `bump`
///   and `public_key` is off the curve and equals `address`, and `signature`
///   verifies over `message` with `public_key` under the scheme. For
///   ML-DSA-44 that is ML-DSA.Verify of FIPS 204 with an empty context
///   string. Any bump that gives the address passes, canonical or not.
///
/// A field of the wrong length for the scheme fails. Nothing here reads
/// account state.
pub fn verify_typed_signature(
    scheme: SignatureScheme,
    bump: &[u8],
    public_key: &[u8],
    signature: &[u8],
    address: &Address,
    message: &[u8],
) -> bool {
    if bump.len() != scheme.bump_len()
        || public_key.len() != scheme.public_key_len()
        || signature.len() != scheme.signature_len()
    {
        return false;
    }
    match scheme {
        SignatureScheme::Ed25519 => <[u8; 64]>::try_from(signature)
            .is_ok_and(|bytes| Signature::from(bytes).verify(address.as_ref(), message)),
        SignatureScheme::MlDsa44 => {
            // 1. The address the entry derives is off the curve and is the
            //    signer's.
            let derived = match create_typed_signer_address(scheme, public_key, bump[0]) {
                Ok(derived) => derived,
                Err(_) => return false,
            };
            if derived.is_on_curve() || derived != *address {
                return false;
            }
            // 2. The signature verifies under the inline public key.
            let (Ok(public_key), Ok(signature)) = (
                <[u8; ML_DSA_44_PUBLIC_KEY_LEN]>::try_from(public_key),
                <[u8; ML_DSA_44_SIGNATURE_LEN]>::try_from(signature),
            ) else {
                return false;
            };
            ml_dsa_44::PublicKey::try_from_bytes(public_key)
                .is_ok_and(|key| key.verify(message, &signature, &[]))
        }
    }
}

/// What must be known of a signer before it signs: its scheme and, for a
/// scheme other than Ed25519, its bump and public key. They fix the length of
/// the signer's entry, so an unsigned transaction cannot be written without
/// them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignerDescription {
    /// An Ed25519 key: its address. The default for a signer nothing
    /// describes.
    Ed25519(Address),
    /// An ML-DSA-44 key and the bump of its address.
    MlDsa44 {
        bump: u8,
        public_key: Box<[u8; ML_DSA_44_PUBLIC_KEY_LEN]>,
    },
}

impl SignerDescription {
    /// An ML-DSA-44 key at its canonical bump.
    pub fn ml_dsa_44(public_key: &[u8; ML_DSA_44_PUBLIC_KEY_LEN]) -> Result<Self, Error> {
        let (_, bump) = find_typed_signer_address(SignatureScheme::MlDsa44, public_key)?;
        Ok(Self::MlDsa44 {
            bump,
            public_key: Box::new(*public_key),
        })
    }

    /// An ML-DSA-44 key at a bump of the caller's, refused when that bump
    /// gives no address.
    pub fn ml_dsa_44_with_bump(
        public_key: &[u8; ML_DSA_44_PUBLIC_KEY_LEN],
        bump: u8,
    ) -> Result<Self, Error> {
        create_typed_signer_address(SignatureScheme::MlDsa44, public_key, bump)?;
        Ok(Self::MlDsa44 {
            bump,
            public_key: Box::new(*public_key),
        })
    }

    /// The signer's scheme.
    pub fn scheme(&self) -> SignatureScheme {
        match self {
            Self::Ed25519(_) => SignatureScheme::Ed25519,
            Self::MlDsa44 { .. } => SignatureScheme::MlDsa44,
        }
    }

    /// The signer's address in the message.
    pub fn address(&self) -> Result<Address, Error> {
        match self {
            Self::Ed25519(address) => Ok(*address),
            Self::MlDsa44 { bump, public_key } => {
                create_typed_signer_address(SignatureScheme::MlDsa44, &public_key[..], *bump)
            }
        }
    }

    /// The signer's entry before it signs: everything but the signature,
    /// whose bytes are zero.
    pub fn unsigned_signature(&self) -> TypedSignature {
        match self {
            Self::Ed25519(_) => TypedSignature::default(),
            Self::MlDsa44 { bump, public_key } => {
                TypedSignature::new_ml_dsa_44(*bump, **public_key, [0; ML_DSA_44_SIGNATURE_LEN])
            }
        }
    }
}

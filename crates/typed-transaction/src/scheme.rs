//! Signature schemes: the one-byte identifier that begins every typed
//! signature and fixes its length.

use crate::Error;

/// A signature scheme of SIMD-0759: an algorithm with a fixed public key
/// length and a fixed signature length, named by one byte.
///
/// The proposal's feature gate enables these two. A later proposal may add
/// more, each with its own gate: until this crate knows one, a transaction
/// that uses it fails to parse, as the proposal requires of a scheme that is
/// unknown or not active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum SignatureScheme {
    /// `0x00`: Ed25519. The signer's address is its public key, so the entry
    /// carries neither a bump nor a key.
    Ed25519 = 0x00,
    /// `0x01`: ML-DSA-44 (FIPS 204), empty context, not pre-hashed.
    MlDsa44 = 0x01,
}

impl SignatureScheme {
    /// Every scheme this crate knows, in identifier order.
    pub const ALL: [Self; 2] = [Self::Ed25519, Self::MlDsa44];

    /// The identifier byte on the wire.
    pub const fn id(self) -> u8 {
        self as u8
    }

    /// `BUMP_LEN`: the bytes of bump an entry carries.
    pub const fn bump_len(self) -> usize {
        match self {
            Self::Ed25519 => 0,
            Self::MlDsa44 => 1,
        }
    }

    /// `PK_LEN`: the bytes of public key an entry carries.
    pub const fn public_key_len(self) -> usize {
        match self {
            Self::Ed25519 => 0,
            Self::MlDsa44 => 1312,
        }
    }

    /// `SIG_LEN`: the bytes of signature an entry carries.
    pub const fn signature_len(self) -> usize {
        match self {
            Self::Ed25519 => 64,
            Self::MlDsa44 => 2420,
        }
    }

    /// The whole entry on the wire: the scheme byte, bump, public key and
    /// signature. 65 bytes for Ed25519 and 3,734 for ML-DSA-44.
    pub const fn entry_len(self) -> usize {
        1 + self.bump_len() + self.public_key_len() + self.signature_len()
    }

    /// Whether signers of this scheme have a derived (typed signer) address.
    /// False for Ed25519 alone, whose address is its public key.
    pub const fn has_typed_signer_address(self) -> bool {
        !matches!(self, Self::Ed25519)
    }
}

impl TryFrom<u8> for SignatureScheme {
    type Error = Error;

    fn try_from(id: u8) -> Result<Self, Error> {
        match id {
            0x00 => Ok(Self::Ed25519),
            0x01 => Ok(Self::MlDsa44),
            other => Err(Error::UnknownScheme(other)),
        }
    }
}

impl From<SignatureScheme> for u8 {
    fn from(scheme: SignatureScheme) -> u8 {
        scheme.id()
    }
}

impl core::fmt::Display for SignatureScheme {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Ed25519 => "Ed25519",
            Self::MlDsa44 => "ML-DSA-44",
        })
    }
}

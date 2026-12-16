//! Signers of typed signatures: any Ed25519 `Signer` of the SDK, and an
//! ML-DSA-44 keypair.

use fips204::ml_dsa_44;
use fips204::traits::{KeyGen, SerDes, Signer as _, Verifier};
use sha2::{Digest, Sha256};
use solana_address::Address;
use solana_signer::{Signer, SignerError};
use zeroize::Zeroizing;

use crate::address::{create_typed_signer_address, find_typed_signer_address};
use crate::signature::{ML_DSA_44_PUBLIC_KEY_LEN, ML_DSA_44_SIGNATURE_LEN};
use crate::{Error, SignatureScheme, SignerDescription, TypedSignature};

/// The bytes of an ML-DSA-44 private key in FIPS 204's encoding (`skEncode`).
pub const ML_DSA_44_PRIVATE_KEY_LEN: usize = 2560;

/// The domain separator of the key derivation SIMD-0759 recommends.
pub const ML_DSA_44_KEY_DERIVE_DOMAIN: &[u8] = b"solana-ml-dsa-44-key-derive-v1";

/// What [`MlDsa44Keypair::from_expanded_bytes`] signs to see that a private
/// key and a public key belong together.
const KEY_PAIR_PROBE: &[u8] = b"typed-transaction: do these two keys belong together?";

/// A signer of a v2 transaction, of any scheme.
///
/// It is the counterpart of [`solana_signer::Signer`], which signs Ed25519
/// alone. Every `Signer` is a `TypedSigner` of scheme `0x00` already, so a
/// `Keypair` is passed where a typed signer is asked for. The methods are
/// named apart from `Signer`'s, so that a type with both traits in scope has
/// no call that could mean either.
pub trait TypedSigner {
    /// The scheme this signer signs with.
    fn scheme(&self) -> SignatureScheme;

    /// The signer's address in a message: an Ed25519 public key, or the
    /// typed signer address of a key of another scheme.
    fn try_address(&self) -> Result<Address, SignerError>;

    /// The address, or the all-zeros address if the signer has none.
    fn address(&self) -> Address {
        self.try_address().unwrap_or_default()
    }

    /// What an unsigned transaction must hold of this signer.
    fn try_description(&self) -> Result<SignerDescription, SignerError>;

    /// The signer's whole entry for `message`, the bytes of a v2
    /// transaction before its signatures.
    fn try_sign_typed_message(&self, message: &[u8]) -> Result<TypedSignature, SignerError>;
}

/// Every Ed25519 signer of the SDK signs v2 transactions with scheme `0x00`.
impl<T: Signer + ?Sized> TypedSigner for T {
    fn scheme(&self) -> SignatureScheme {
        SignatureScheme::Ed25519
    }

    fn try_address(&self) -> Result<Address, SignerError> {
        self.try_pubkey()
    }

    fn try_description(&self) -> Result<SignerDescription, SignerError> {
        self.try_pubkey().map(SignerDescription::Ed25519)
    }

    fn try_sign_typed_message(&self, message: &[u8]) -> Result<TypedSignature, SignerError> {
        self.try_sign_message(message).map(TypedSignature::Ed25519)
    }
}

/// `xi = sha256("solana-ml-dsa-44-key-derive-v1" || seed)`: the 32 bytes
/// `ML-DSA.KeyGen_internal` takes, from a wallet's 32-byte secret seed, as
/// SIMD-0759 recommends wallets derive them. Validators do not enforce it.
pub fn derive_ml_dsa_44_xi(seed: &[u8; 32]) -> Zeroizing<[u8; 32]> {
    let mut hasher = Sha256::new();
    hasher.update(ML_DSA_44_KEY_DERIVE_DOMAIN);
    hasher.update(seed);
    Zeroizing::new(hasher.finalize().into())
}

/// An ML-DSA-44 key that signs v2 transactions with scheme `0x01`, and its
/// typed signer address.
///
/// The private key is wiped when the keypair is dropped, and `Debug` shows
/// the address and bump only.
pub struct MlDsa44Keypair {
    // fips204's private key wipes itself on drop.
    private_key: Box<ml_dsa_44::PrivateKey>,
    public_key: Box<[u8; ML_DSA_44_PUBLIC_KEY_LEN]>,
    bump: u8,
    address: Address,
}

impl MlDsa44Keypair {
    /// The key of a 32-byte secret seed, by the derivation SIMD-0759
    /// recommends: `KeyGen_internal(sha256("solana-ml-dsa-44-key-derive-v1"
    /// || seed))`.
    pub fn from_seed(seed: &[u8; 32]) -> Result<Self, Error> {
        Self::from_xi(&derive_ml_dsa_44_xi(seed))
    }

    /// The key `ML-DSA.KeyGen_internal(xi)` (FIPS 204, Algorithm 6) makes,
    /// for a wallet that derives `xi` its own way.
    pub fn from_xi(xi: &[u8; 32]) -> Result<Self, Error> {
        let (public_key, private_key) = ml_dsa_44::KG::keygen_from_seed(xi);
        Self::new(private_key, public_key.into_bytes())
    }

    /// A key that exists already, from its private key in FIPS 204's
    /// 2,560-byte encoding and its public key. Fails when the bytes are not a
    /// private key, or when `public_key` is not the key they sign for.
    pub fn from_expanded_bytes(
        private_key: &[u8; ML_DSA_44_PRIVATE_KEY_LEN],
        public_key: &[u8; ML_DSA_44_PUBLIC_KEY_LEN],
    ) -> Result<Self, Error> {
        // `try_from_bytes` takes the array by value: the copy is wiped.
        let copy = Zeroizing::new(*private_key);
        let private_key = ml_dsa_44::PrivateKey::try_from_bytes(*copy)
            .map_err(|_| Error::InvalidKey("not an ML-DSA-44 private key"))?;
        // The two belong together if what the private key signs verifies
        // under the public key. (fips204 can make the public key again from
        // the private one, but a debug build of it panics on a private key
        // whose parts disagree, instead of saying so.) The probe is signed
        // with fixed randomness and never leaves this function; it is not a
        // message of any protocol.
        let mismatch = Error::InvalidKey("the public key is not the private key's");
        let probe = private_key
            .try_sign_with_seed(&[0; 32], KEY_PAIR_PROBE, &[])
            .map_err(|_| mismatch.clone())?;
        let verifies = ml_dsa_44::PublicKey::try_from_bytes(*public_key)
            .is_ok_and(|key| key.verify(KEY_PAIR_PROBE, &probe, &[]));
        if !verifies {
            return Err(mismatch);
        }
        Self::new(private_key, *public_key)
    }

    fn new(
        private_key: ml_dsa_44::PrivateKey,
        public_key: [u8; ML_DSA_44_PUBLIC_KEY_LEN],
    ) -> Result<Self, Error> {
        let (address, bump) = find_typed_signer_address(SignatureScheme::MlDsa44, &public_key)?;
        Ok(Self {
            private_key: Box::new(private_key),
            public_key: Box::new(public_key),
            bump,
            address,
        })
    }

    /// The same key at another bump, and so at another address. A key made
    /// here is at its canonical bump, which is the one to use: this is for an
    /// address that was funded at another. Fails when `bump` gives a point of
    /// the curve.
    pub fn with_bump(mut self, bump: u8) -> Result<Self, Error> {
        self.address =
            create_typed_signer_address(SignatureScheme::MlDsa44, &self.public_key[..], bump)?;
        self.bump = bump;
        Ok(self)
    }

    /// The 1,312-byte public key.
    pub fn public_key(&self) -> &[u8; ML_DSA_44_PUBLIC_KEY_LEN] {
        &self.public_key
    }

    /// The bump of [`Self::address`].
    pub fn bump(&self) -> u8 {
        self.bump
    }

    /// The typed signer address: what a message names as this signer.
    pub fn address(&self) -> Address {
        self.address
    }

    /// What an unsigned transaction must hold of this signer.
    pub fn description(&self) -> SignerDescription {
        SignerDescription::MlDsa44 {
            bump: self.bump,
            public_key: self.public_key.clone(),
        }
    }

    /// A signature over `message` with an empty context string, not
    /// pre-hashed: ML-DSA.Sign of FIPS 204, hedged, so two signatures of one
    /// message differ and both verify.
    pub fn sign_message(
        &self,
        message: &[u8],
    ) -> Result<[u8; ML_DSA_44_SIGNATURE_LEN], SignerError> {
        self.private_key
            .try_sign(message, &[])
            .map_err(|error| SignerError::Custom(format!("ML-DSA-44 signing failed: {error}")))
    }
}

impl core::fmt::Debug for MlDsa44Keypair {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("MlDsa44Keypair")
            .field("address", &self.address)
            .field("bump", &self.bump)
            .finish_non_exhaustive()
    }
}

impl TypedSigner for MlDsa44Keypair {
    fn scheme(&self) -> SignatureScheme {
        SignatureScheme::MlDsa44
    }

    fn try_address(&self) -> Result<Address, SignerError> {
        Ok(self.address)
    }

    fn try_description(&self) -> Result<SignerDescription, SignerError> {
        Ok(self.description())
    }

    fn try_sign_typed_message(&self, message: &[u8]) -> Result<TypedSignature, SignerError> {
        Ok(TypedSignature::new_ml_dsa_44(
            self.bump,
            *self.public_key,
            self.sign_message(message)?,
        ))
    }
}

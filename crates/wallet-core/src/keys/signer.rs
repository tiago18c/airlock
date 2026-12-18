use crate::error::SignError;
use crate::typed_tx::SignerDescription;
use fips204::ml_dsa_44;
use fips204::traits::{KeyGen, SerDes, Signer as _, Verifier as _};
use sha2::{Digest, Sha256};
use solana_keypair::Keypair;
use solana_pubkey::Pubkey;
use solana_signature::Signature;
use solana_signer::{Signer as SolanaSigner, SignerError};
use solana_typed_signature::{
    derive_address, find_address, SignatureScheme, TypedSignatures, TypedSigner,
    ML_DSA_44_PUBLIC_KEY_BYTES, ML_DSA_44_SIGNATURE_BYTES,
};
use zeroize::Zeroizing;

/// A key that signs for an address.
///
/// An Ed25519 key implements [`pubkey`](Self::pubkey) and
/// [`try_sign_message`](Self::try_sign_message) and nothing else. A key of
/// another scheme, which signs v2 transactions alone (SIMD-0759), says so in
/// the other three, and refuses `try_sign_message`.
pub trait WalletSigner: Send + Sync {
    /// The address a message names this signer by: an Ed25519 public key, or
    /// the typed signer address of a key of another scheme.
    fn pubkey(&self) -> Pubkey;

    /// An Ed25519 signature over `message`. An error for a key of another
    /// scheme.
    fn try_sign_message(&self, message: &[u8]) -> Result<Signature, SignError>;

    /// The scheme this key signs with.
    fn scheme(&self) -> SignatureScheme {
        SignatureScheme::Ed25519
    }

    /// What an unsigned v2 transaction must hold of this signer.
    fn description(&self) -> SignerDescription {
        SignerDescription::Ed25519(self.pubkey())
    }

    /// Appends the signer's whole entry in a v2 transaction whose message is
    /// `message` to `signatures`, as the SDK's `TypedSigner` does: for an
    /// Ed25519 key, the signature [`try_sign_message`](Self::try_sign_message)
    /// makes.
    fn try_sign_typed(
        &self,
        message: &[u8],
        signatures: &mut TypedSignatures,
    ) -> Result<(), SignError> {
        signatures.push_ed25519(&self.try_sign_message(message)?);
        Ok(())
    }
}

pub struct KeypairSigner {
    keypair: Keypair,
}

impl KeypairSigner {
    pub fn from_keypair(keypair: Keypair) -> Self {
        Self { keypair }
    }

    pub fn from_seed(seed: &[u8]) -> Result<Self, SignError> {
        let secret: [u8; 32] = seed
            .try_into()
            .map_err(|_| SignError::Message("keypair seed must be 32 bytes".into()))?;
        Ok(Self {
            keypair: Keypair::new_from_array(secret),
        })
    }

    pub fn new_random() -> Self {
        Self {
            keypair: Keypair::new(),
        }
    }

    pub fn seed_bytes(&self) -> [u8; 32] {
        *self.keypair.secret_bytes()
    }
}

impl WalletSigner for KeypairSigner {
    fn pubkey(&self) -> Pubkey {
        SolanaSigner::pubkey(&self.keypair)
    }

    fn try_sign_message(&self, message: &[u8]) -> Result<Signature, SignError> {
        Ok(SolanaSigner::sign_message(&self.keypair, message))
    }
}

/// The bytes of an ML-DSA-44 private key in FIPS 204's encoding
/// (`skEncode`), as the vault keeps an account's ML-DSA-44 key.
pub const ML_DSA_44_PRIVATE_KEY_LEN: usize = 2560;

/// The domain separator of the key derivation SIMD-0759 recommends, which
/// the SDK's `solana-ml-dsa-keypair` uses.
pub const ML_DSA_44_KEY_DERIVE_DOMAIN: &[u8] = b"solana-ml-dsa-44-key-derive-v1";

/// What [`MlDsa44Signer::from_expanded_bytes`] signs to see that a private
/// key and a public key belong together.
const KEY_PAIR_PROBE: &[u8] = b"airlock: do these two ML-DSA-44 keys belong together?";

/// An ML-DSA-44 key, which signs v2 transactions as the typed signer at its
/// address.
///
/// The SDK's `MlDsa44Keypair` is made from a 32-byte seed only, by the
/// derivation SIMD-0759 recommends. An account's ML-DSA-44 key is derived
/// another way (`wallets::vector::phrase`) and kept as FIPS 204's expanded
/// private key, so this signer is fips204's, and hands the SDK the typed
/// signature it makes ([`TypedSigner`]). Signing is ML-DSA.Sign of FIPS 204,
/// hedged, with the 32 bytes of its address as the context string, as the
/// SDK's: a signature holds for the address it was made for and no other.
///
/// The private key is wiped when the signer is dropped (fips204 wipes it),
/// and `Debug` shows the address and bump only.
pub struct MlDsa44Signer {
    private_key: Box<ml_dsa_44::PrivateKey>,
    public_key: Box<[u8; ML_DSA_44_PUBLIC_KEY_BYTES]>,
    bump: u8,
    address: Pubkey,
}

impl MlDsa44Signer {
    /// The key whose private key, in FIPS 204's 2,560-byte encoding, is
    /// `private_key` and whose public key is `public_key`, at its canonical
    /// bump. The bytes are the caller's to wipe: no copy outlives this call
    /// but the key itself. Fails when they are not a private key, or not
    /// this public key's.
    pub fn from_expanded_bytes(private_key: &[u8], public_key: &[u8]) -> Result<Self, SignError> {
        let private_key: &[u8; ML_DSA_44_PRIVATE_KEY_LEN] =
            private_key.try_into().map_err(|_| {
                SignError::Message(format!(
                    "an ML-DSA-44 private key is {ML_DSA_44_PRIVATE_KEY_LEN} bytes"
                ))
            })?;
        let public_key: &[u8; ML_DSA_44_PUBLIC_KEY_BYTES] =
            public_key.try_into().map_err(|_| {
                SignError::Message(format!(
                    "an ML-DSA-44 public key is {ML_DSA_44_PUBLIC_KEY_BYTES} bytes"
                ))
            })?;
        // `try_from_bytes` takes the array by value: the copy is wiped.
        let copy = Zeroizing::new(*private_key);
        let private_key = ml_dsa_44::PrivateKey::try_from_bytes(*copy)
            .map_err(|_| SignError::Message("not an ML-DSA-44 private key".into()))?;
        // The two belong together if what the private key signs verifies
        // under the public key. (fips204 can make the public key again from
        // the private one, but a debug build of it panics on a private key
        // whose parts disagree, instead of saying so.) The probe is signed
        // with fixed randomness and never leaves this function; it is not a
        // message of any protocol.
        let mismatch = || SignError::Message("the public key is not the private key's".into());
        let probe = private_key
            .try_sign_with_seed(&[0; 32], KEY_PAIR_PROBE, &[])
            .map_err(|_| mismatch())?;
        let verifies = ml_dsa_44::PublicKey::try_from_bytes(*public_key)
            .is_ok_and(|key| key.verify(KEY_PAIR_PROBE, &probe, &[]));
        if !verifies {
            return Err(mismatch());
        }
        Self::new(private_key, *public_key)
    }

    /// The key `ML-DSA.KeyGen_internal(xi)` (FIPS 204, Algorithm 6) makes.
    pub fn from_xi(xi: &[u8; 32]) -> Result<Self, SignError> {
        let (public_key, private_key) = ml_dsa_44::KG::keygen_from_seed(xi);
        Self::new(private_key, public_key.into_bytes())
    }

    /// The key of a 32-byte secret seed by the derivation SIMD-0759
    /// recommends, the SDK's `MlDsa44Keypair::from_seed`:
    /// `KeyGen_internal(sha256("solana-ml-dsa-44-key-derive-v1" || seed))`.
    /// An account's key is not made this way: this is for tests.
    pub fn from_seed(seed: &[u8; 32]) -> Result<Self, SignError> {
        let mut hasher = Sha256::new();
        hasher.update(ML_DSA_44_KEY_DERIVE_DOMAIN);
        hasher.update(seed);
        let xi = Zeroizing::new(<[u8; 32]>::from(hasher.finalize()));
        Self::from_xi(&xi)
    }

    fn new(
        private_key: ml_dsa_44::PrivateKey,
        public_key: [u8; ML_DSA_44_PUBLIC_KEY_BYTES],
    ) -> Result<Self, SignError> {
        let (address, bump) = find_address(SignatureScheme::MlDsa44, &public_key)
            .ok_or_else(|| SignError::Message("no bump gives this key an address".into()))?;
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
    pub fn with_bump(mut self, bump: u8) -> Result<Self, SignError> {
        self.address = derive_address(SignatureScheme::MlDsa44, bump, &self.public_key[..])
            .ok_or_else(|| SignError::Message(format!("bump {bump} gives no address")))?;
        self.bump = bump;
        Ok(self)
    }

    /// The 1,312-byte public key.
    pub fn public_key(&self) -> &[u8; ML_DSA_44_PUBLIC_KEY_BYTES] {
        &self.public_key
    }

    /// The bump of the address.
    pub fn bump(&self) -> u8 {
        self.bump
    }

    /// A signature over `message` with the address as the context string,
    /// not pre-hashed: ML-DSA.Sign of FIPS 204, hedged, so two signatures of
    /// one message differ and both verify.
    pub fn sign(&self, message: &[u8]) -> Result<[u8; ML_DSA_44_SIGNATURE_BYTES], SignError> {
        self.private_key
            .try_sign(message, self.address.as_ref())
            .map_err(|error| SignError::Message(format!("ML-DSA-44 signing failed: {error}")))
    }
}

impl std::fmt::Debug for MlDsa44Signer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MlDsa44Signer")
            .field("address", &self.address)
            .field("bump", &self.bump)
            .finish_non_exhaustive()
    }
}

impl WalletSigner for MlDsa44Signer {
    fn pubkey(&self) -> Pubkey {
        self.address
    }

    fn try_sign_message(&self, _message: &[u8]) -> Result<Signature, SignError> {
        Err(SignError::Message(
            "an ML-DSA-44 key makes no Ed25519 signature: it signs v2 transactions only".into(),
        ))
    }

    fn scheme(&self) -> SignatureScheme {
        SignatureScheme::MlDsa44
    }

    fn description(&self) -> SignerDescription {
        SignerDescription::MlDsa44 {
            bump: self.bump,
            public_key: self.public_key.clone(),
        }
    }

    fn try_sign_typed(
        &self,
        message: &[u8],
        signatures: &mut TypedSignatures,
    ) -> Result<(), SignError> {
        signatures
            .push_parts(
                SignatureScheme::MlDsa44,
                self.bump,
                &self.public_key[..],
                &self.sign(message)?,
            )
            .map_err(|err| SignError::Message(err.to_string()))
    }
}

/// The SDK's signers take it as they take its own `MlDsa44Keypair`.
impl TypedSigner for MlDsa44Signer {
    fn try_address(&self) -> Result<Pubkey, SignerError> {
        Ok(self.address)
    }

    fn try_sign_typed(
        &self,
        message: &[u8],
        signatures: &mut TypedSignatures,
    ) -> Result<(), SignerError> {
        WalletSigner::try_sign_typed(self, message, signatures)
            .map_err(|err| SignerError::Custom(err.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solana_typed_signature::TypedSignature;

    /// The one entry `signer` makes over `message`.
    fn entry(signer: &dyn WalletSigner, message: &[u8]) -> TypedSignatures {
        let mut signatures = TypedSignatures::new();
        signer.try_sign_typed(message, &mut signatures).unwrap();
        assert_eq!(signatures.len(), 1);
        signatures
    }

    #[test]
    fn an_ed25519_key_gives_a_typed_entry_of_its_signature() {
        let signer = KeypairSigner::new_random();
        assert_eq!(signer.scheme(), SignatureScheme::Ed25519);
        assert_eq!(
            signer.description(),
            SignerDescription::Ed25519(signer.pubkey())
        );
        let signatures = entry(&signer, b"hello");
        let entry = signatures.first().unwrap();
        assert!(entry.verify(&signer.pubkey(), b"hello"));
        assert_eq!(entry.prefixed_len(), 65);
    }

    #[test]
    fn an_ml_dsa_44_key_signs_as_the_typed_signer_at_its_address() {
        let signer = MlDsa44Signer::from_seed(&[7; 32]).unwrap();
        let address = signer.pubkey();
        assert!(!address.is_on_curve());
        assert_eq!(signer.scheme(), SignatureScheme::MlDsa44);
        assert_eq!(
            signer.description(),
            SignerDescription::ml_dsa_44(signer.public_key()).unwrap()
        );

        let signatures = entry(&signer, b"hello");
        let entry: TypedSignature = signatures.first().unwrap();
        assert_eq!(entry.bump(), signer.bump());
        assert_eq!(entry.public_key(), signer.public_key());
        assert!(entry.verify(&address, b"hello"));
        assert!(!entry.verify(&address, b"other"));
        assert!(!entry.verify(&Pubkey::new_from_array([1; 32]), b"hello"));
        // It makes no Ed25519 signature, and shows no key.
        assert!(signer.try_sign_message(b"hello").is_err());
        let shown = format!("{signer:?}");
        assert!(shown.contains(&address.to_string()), "{shown}");
        assert!(shown.len() < 200, "{shown}");
    }

    /// A key made from a seed is the SDK's key of that seed: the same public
    /// key, address and bump. And what this fips204 signer signs, the SDK's
    /// verifier (RustCrypto's ml-dsa) takes, as fips204 takes what the SDK's
    /// own signer makes.
    #[test]
    fn an_ml_dsa_44_key_is_the_sdk_s_and_each_verifies_the_other() {
        use solana_ml_dsa_keypair::MlDsa44Keypair;
        for seed in [[0u8; 32], [7; 32], core::array::from_fn(|at| at as u8)] {
            let ours = MlDsa44Signer::from_seed(&seed).unwrap();
            let sdk = MlDsa44Keypair::from_seed(&seed);
            assert_eq!(ours.public_key(), sdk.public_key());
            assert_eq!(ours.pubkey(), sdk.address());
            assert_eq!(ours.bump(), sdk.bump());

            let ours_signed = entry(&ours, b"a v2 message");
            assert!(ours_signed
                .first()
                .unwrap()
                .verify(&sdk.address(), b"a v2 message"));
            let mut sdk_signed = TypedSignatures::new();
            sdk.try_sign_typed(b"a v2 message", &mut sdk_signed)
                .unwrap();
            let theirs = sdk_signed.first().unwrap();
            let public = ml_dsa_44::PublicKey::try_from_bytes(*ours.public_key()).unwrap();
            assert!(public.verify(
                b"a v2 message",
                theirs.signature().try_into().unwrap(),
                sdk.address().as_ref()
            ));
            assert!(!public.verify(b"a v2 message", theirs.signature().try_into().unwrap(), &[]));
        }
        // The SDK's own vector for the seed 00 01 .. 1f.
        let vector = MlDsa44Signer::from_seed(&core::array::from_fn(|at| at as u8)).unwrap();
        assert_eq!(
            vector.pubkey().to_string(),
            "ANs5WiVVQwFjf89gEkMyDbSHCfKm2UznpRjMCkhfaRGz"
        );
        assert_eq!(vector.bump(), 253);
    }

    #[test]
    fn an_ml_dsa_44_key_is_read_from_its_bytes_and_refused_when_they_disagree() {
        let (public, private) = ml_dsa_44::KG::keygen_from_seed(&[5; 32]);
        let (public, private) = (public.into_bytes(), private.into_bytes());
        let signer = MlDsa44Signer::from_expanded_bytes(&private, &public).unwrap();
        assert_eq!(signer.public_key(), &public);
        assert_eq!(
            signer.pubkey(),
            MlDsa44Signer::from_xi(&[5; 32]).unwrap().pubkey()
        );

        let (other, _) = ml_dsa_44::KG::keygen_from_seed(&[6; 32]);
        assert!(MlDsa44Signer::from_expanded_bytes(&private, &other.into_bytes()).is_err());
        assert!(MlDsa44Signer::from_expanded_bytes(&private[1..], &public).is_err());
        assert!(MlDsa44Signer::from_expanded_bytes(&private, &public[1..]).is_err());
    }

    #[test]
    fn another_bump_is_another_address() {
        let signer = MlDsa44Signer::from_seed(&[7; 32]).unwrap();
        let canonical = (signer.pubkey(), signer.bump());
        let lower = (0..canonical.1)
            .rev()
            .find(|bump| {
                derive_address(SignatureScheme::MlDsa44, *bump, signer.public_key()).is_some()
            })
            .unwrap();
        let moved = signer.with_bump(lower).unwrap();
        assert_eq!(moved.bump(), lower);
        assert_ne!(moved.pubkey(), canonical.0);
        let signatures = entry(&moved, b"hello");
        assert!(signatures
            .first()
            .unwrap()
            .verify(&moved.pubkey(), b"hello"));
    }

    #[test]
    fn a_keypair_signs_what_its_address_verifies() {
        let signer = KeypairSigner::new_random();
        let pk = signer.pubkey();
        let sig = signer.try_sign_message(b"hello").unwrap();
        assert!(sig.verify(pk.as_ref(), b"hello"));
        assert_eq!(
            KeypairSigner::from_seed(&signer.seed_bytes())
                .unwrap()
                .pubkey(),
            pk
        );
    }
}

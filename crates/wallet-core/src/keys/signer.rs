use crate::error::SignError;
use solana_keypair::Keypair;
use solana_pubkey::Pubkey;
use solana_signature::Signature;
use solana_signer::Signer as SolanaSigner;
use typed_transaction::{
    MlDsa44Keypair, SignatureScheme, SignerDescription, TypedSignature, TypedSigner,
    ML_DSA_44_PRIVATE_KEY_LEN, ML_DSA_44_PUBLIC_KEY_LEN,
};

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

    /// The signer's whole entry in a v2 transaction whose message is
    /// `message`: for an Ed25519 key, the signature
    /// [`try_sign_message`](Self::try_sign_message) makes.
    fn try_sign_typed(&self, message: &[u8]) -> Result<TypedSignature, SignError> {
        self.try_sign_message(message).map(TypedSignature::Ed25519)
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

/// An ML-DSA-44 key, which signs v2 transactions as the typed signer at its
/// address.
///
/// The private key is wiped when the signer is dropped, and `Debug` shows
/// the address and bump only.
pub struct MlDsa44Signer {
    keypair: MlDsa44Keypair,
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
        let public_key: &[u8; ML_DSA_44_PUBLIC_KEY_LEN] = public_key.try_into().map_err(|_| {
            SignError::Message(format!(
                "an ML-DSA-44 public key is {ML_DSA_44_PUBLIC_KEY_LEN} bytes"
            ))
        })?;
        MlDsa44Keypair::from_expanded_bytes(private_key, public_key)
            .map(Self::from_keypair)
            .map_err(|err| SignError::Message(err.to_string()))
    }

    pub fn from_keypair(keypair: MlDsa44Keypair) -> Self {
        Self { keypair }
    }

    /// The 1,312-byte public key.
    pub fn public_key(&self) -> &[u8; ML_DSA_44_PUBLIC_KEY_LEN] {
        self.keypair.public_key()
    }

    /// The bump of the address.
    pub fn bump(&self) -> u8 {
        self.keypair.bump()
    }
}

impl std::fmt::Debug for MlDsa44Signer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MlDsa44Signer")
            .field("address", &self.keypair.address())
            .field("bump", &self.keypair.bump())
            .finish_non_exhaustive()
    }
}

impl WalletSigner for MlDsa44Signer {
    fn pubkey(&self) -> Pubkey {
        self.keypair.address()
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
        self.keypair.description()
    }

    fn try_sign_typed(&self, message: &[u8]) -> Result<TypedSignature, SignError> {
        self.keypair
            .try_sign_typed_message(message)
            .map_err(|err| SignError::Message(err.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ed25519_key_gives_a_typed_entry_of_its_signature() {
        let signer = KeypairSigner::new_random();
        assert_eq!(signer.scheme(), SignatureScheme::Ed25519);
        assert_eq!(
            signer.description(),
            SignerDescription::Ed25519(signer.pubkey())
        );
        let entry = signer.try_sign_typed(b"hello").unwrap();
        assert!(entry.verify(&signer.pubkey(), b"hello"));
        assert_eq!(entry.encoded_len(), 65);
    }

    #[test]
    fn an_ml_dsa_44_key_signs_as_the_typed_signer_at_its_address() {
        let keypair = MlDsa44Keypair::from_seed(&[7; 32]).unwrap();
        let (address, description) = (keypair.address(), keypair.description());
        let signer = MlDsa44Signer::from_keypair(keypair);
        assert_eq!(signer.pubkey(), address);
        assert!(!address.is_on_curve());
        assert_eq!(signer.scheme(), SignatureScheme::MlDsa44);
        assert_eq!(signer.description(), description);

        let entry = signer.try_sign_typed(b"hello").unwrap();
        assert!(entry.verify(&address, b"hello"));
        assert!(!entry.verify(&address, b"other"));
        assert!(!entry.verify(&Pubkey::new_from_array([1; 32]), b"hello"));
        // It makes no Ed25519 signature, and shows no key.
        assert!(signer.try_sign_message(b"hello").is_err());
        let shown = format!("{signer:?}");
        assert!(shown.contains(&address.to_string()), "{shown}");
        assert!(shown.len() < 200, "{shown}");
    }

    #[test]
    fn an_ml_dsa_44_key_is_read_from_its_bytes_and_refused_when_they_disagree() {
        use fips204::traits::{KeyGen, SerDes};
        let (public, private) = fips204::ml_dsa_44::KG::keygen_from_seed(&[5; 32]);
        let (public, private) = (public.into_bytes(), private.into_bytes());
        let signer = MlDsa44Signer::from_expanded_bytes(&private, &public).unwrap();
        assert_eq!(signer.public_key(), &public);
        assert_eq!(
            signer.pubkey(),
            MlDsa44Keypair::from_xi(&[5; 32]).unwrap().address()
        );

        let (other, _) = fips204::ml_dsa_44::KG::keygen_from_seed(&[6; 32]);
        assert!(MlDsa44Signer::from_expanded_bytes(&private, &other.into_bytes()).is_err());
        assert!(MlDsa44Signer::from_expanded_bytes(&private[1..], &public).is_err());
        assert!(MlDsa44Signer::from_expanded_bytes(&private, &public[1..]).is_err());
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

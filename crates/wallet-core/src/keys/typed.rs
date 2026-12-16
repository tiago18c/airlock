//! The typed signers a transaction may meet: signers whose key is not an
//! Ed25519 key, each under the address a message names it by.
//!
//! A signer of a v2 transaction (SIMD-0759) has an entry whose length its
//! scheme fixes, and an entry of a scheme other than Ed25519 carries the
//! signer's bump and public key from the start. So a transaction cannot be
//! laid out before those are known. A message names a signer by its 32-byte
//! address alone: this is where the builder finds the rest.

use std::collections::BTreeMap;

use solana_pubkey::Pubkey;
use typed_transaction::{SignatureScheme, SignerDescription, TransactionView, TypedSignature};

/// What the builder needs to lay out a transaction its signers may make a v2
/// one: the description of each typed signer it may meet, by address.
///
/// A transaction is v2 when one of its required signers is in here, and v1
/// otherwise. One read from a v2 transaction ([`Self::of_wire`]) also says
/// to stay v2, so that a transaction rebuilt from it keeps its format when
/// every signer left is an Ed25519 key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TypedSigners {
    by_address: BTreeMap<Pubkey, SignerDescription>,
    stay_v2: bool,
}

impl TypedSigners {
    /// No typed signer: every transaction built with it is v1.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a signer, and gives the address a message names it by. An
    /// Ed25519 key needs no description and is not kept. Fails when the
    /// description's bump gives no address.
    pub fn insert(
        &mut self,
        description: SignerDescription,
    ) -> Result<Pubkey, typed_transaction::Error> {
        let address = description.address()?;
        if description.scheme().has_typed_signer_address() {
            self.by_address.insert(address, description);
        }
        Ok(address)
    }

    /// The typed signers `wire` holds, when it is a v2 transaction: the
    /// scheme, bump and public key of each entry that is not an Ed25519 one
    /// are in it before anyone signs. They are kept as written, under the
    /// address the message names, whether or not they derive it: a rebuild
    /// leaves that as it found it. Empty for any other wire.
    pub fn of_wire(wire: &[u8]) -> Self {
        let Ok(view) = TransactionView::try_new(wire) else {
            return Self::default();
        };
        let mut by_address = BTreeMap::new();
        for (index, entry) in view.entries().iter().enumerate() {
            if !entry.scheme.has_typed_signer_address() {
                continue;
            }
            let (Some(address), Ok(signature)) = (
                view.address(index),
                TypedSignature::from_parts(
                    entry.scheme,
                    &wire[entry.bump.clone()],
                    &wire[entry.public_key.clone()],
                    &wire[entry.signature.clone()],
                ),
            ) else {
                continue;
            };
            if let Some(description) = description_of(&signature) {
                by_address.insert(address, description);
            }
        }
        Self {
            by_address,
            stay_v2: true,
        }
    }

    /// Every signer of `other` added to these. A transaction built with the
    /// result stays v2 if either says so.
    pub fn with(mut self, other: &Self) -> Self {
        for (address, description) in &other.by_address {
            self.by_address.insert(*address, description.clone());
        }
        self.stay_v2 |= other.stay_v2;
        self
    }

    /// The description of the signer at `address`, when it is a typed one.
    pub fn get(&self, address: &Pubkey) -> Option<&SignerDescription> {
        self.by_address.get(address)
    }

    /// Whether `address` is a typed signer of these.
    pub fn contains(&self, address: &Pubkey) -> bool {
        self.by_address.contains_key(address)
    }

    /// The addresses of the typed signers, in order.
    pub fn addresses(&self) -> impl Iterator<Item = &Pubkey> {
        self.by_address.keys()
    }

    /// No typed signer is known.
    pub fn is_empty(&self) -> bool {
        self.by_address.is_empty()
    }

    /// How many typed signers are known.
    pub fn len(&self) -> usize {
        self.by_address.len()
    }

    /// Whether a transaction whose required signers are `required` is a v2
    /// one: one of them is a typed signer, or these were read from a v2
    /// transaction.
    pub fn makes_v2(&self, required: &[Pubkey]) -> bool {
        self.stay_v2 || required.iter().any(|signer| self.contains(signer))
    }

    /// The entry of the signer at `address` before it signs: the typed
    /// signer's, with its bump and public key, or an Ed25519 one.
    pub fn unsigned_entry(&self, address: &Pubkey) -> TypedSignature {
        self.get(address)
            .map(SignerDescription::unsigned_signature)
            .unwrap_or_default()
    }

    /// The bytes one signature of the signer at `address` takes in a
    /// transaction of the format these make for `required`: 64 in a v1
    /// transaction, and the whole entry of its scheme in a v2 one.
    pub fn signature_len(&self, address: &Pubkey, v2: bool) -> usize {
        if !v2 {
            return solana_signature::SIGNATURE_BYTES;
        }
        self.get(address)
            .map_or(SignatureScheme::Ed25519, SignerDescription::scheme)
            .entry_len()
    }
}

/// What an unsigned entry of `signature`'s signer holds. `None` for Ed25519.
fn description_of(signature: &TypedSignature) -> Option<SignerDescription> {
    match signature {
        TypedSignature::Ed25519(_) => None,
        TypedSignature::MlDsa44(entry) => Some(SignerDescription::MlDsa44 {
            bump: entry.bump,
            public_key: Box::new(entry.public_key),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use typed_transaction::{v2, MlDsa44Keypair, Transaction};

    fn key(seed: u8) -> MlDsa44Keypair {
        MlDsa44Keypair::from_seed(&[seed; 32]).unwrap()
    }

    #[test]
    fn a_typed_signer_is_found_by_the_address_a_message_names() {
        let key = key(1);
        let mut signers = TypedSigners::new();
        assert!(signers.is_empty());
        let address = signers.insert(key.description()).unwrap();
        assert_eq!(address, key.address());
        assert_eq!(signers.get(&address), Some(&key.description()));
        assert_eq!(signers.len(), 1);
        assert!(signers.makes_v2(&[Pubkey::new_from_array([9; 32]), address]));
        assert!(!signers.makes_v2(&[Pubkey::new_from_array([9; 32])]));
        assert_eq!(signers.signature_len(&address, true), 3_734);
        assert_eq!(signers.signature_len(&address, false), 64);
        assert_eq!(
            signers.signature_len(&Pubkey::new_from_array([9; 32]), true),
            65
        );
    }

    #[test]
    fn an_ed25519_key_needs_no_description() {
        let ed25519 = Pubkey::new_from_array([3; 32]);
        let mut signers = TypedSigners::new();
        assert_eq!(
            signers.insert(SignerDescription::Ed25519(ed25519)).unwrap(),
            ed25519
        );
        assert!(signers.is_empty());
        assert!(!signers.makes_v2(&[ed25519]));
        assert_eq!(signers.unsigned_entry(&ed25519), TypedSignature::default());
    }

    #[test]
    fn a_v2_wire_gives_its_typed_signers_back_and_stays_v2() {
        let payer = key(1).with_bump(key(1).bump()).unwrap();
        let other = crate::keys::signer::WalletSigner::pubkey(
            &crate::keys::signer::KeypairSigner::from_seed(&[5; 32]).unwrap(),
        );
        let instruction = solana_instruction::Instruction::new_with_bytes(
            Pubkey::new_from_array([9; 32]),
            &[1],
            vec![
                solana_instruction::AccountMeta::new(payer.address(), true),
                solana_instruction::AccountMeta::new_readonly(other, true),
            ],
        );
        let message = v2::Message::try_compile(
            &payer.address(),
            &[instruction],
            solana_hash::Hash::default(),
        )
        .unwrap();
        let wire = Transaction::new_unsigned(message, &[payer.description()])
            .unwrap()
            .serialize();

        let read = TypedSigners::of_wire(&wire);
        assert_eq!(read.len(), 1);
        assert_eq!(read.get(&payer.address()), Some(&payer.description()));
        assert!(!read.contains(&other));
        // With no typed signer left among them, it still says v2.
        assert!(read.makes_v2(&[other]));

        // Any other wire holds none and asks for nothing.
        let none = TypedSigners::of_wire(&[0x81, 1, 0, 0]);
        assert!(none.is_empty());
        assert!(!none.makes_v2(&[other]));
        assert_eq!(TypedSigners::new().with(&read), read);
    }
}

//! Solana v2 transactions with typed signatures, as proposed by SIMD-0759
//! "Typed Transaction Signers": build, serialize, parse, sign and verify.
//!
//! A v2 transaction is a v1 transaction (SIMD-0385) whose version byte is
//! `0x82` and whose signatures are typed: each entry begins with a scheme
//! byte and, for a scheme other than Ed25519, carries the bump and public
//! key of its signer inline. The signer's 32-byte address is derived from
//! them, so a signer of another scheme, the fee payer included, is an
//! ordinary address to the message and to programs.
//!
//! ```text
//! transaction = message || Signatures
//! message     = 0x82 || the body of a v1 message        (what is signed)
//! Signatures  = num_required_signatures entries, each
//!               scheme || bump || public_key || signature
//!
//!   0x00 Ed25519    0 B bump     0 B key   64 B signature     65 B
//!   0x01 ML-DSA-44  1 B bump 1,312 B key 2,420 B signature 3,734 B
//! ```
//!
//! # Status
//!
//! This follows the proposal as it stood in pull request 759 of
//! solana-improvement-documents on 2026-12-16, with status **Idea**. No
//! validator, SDK or test validator implements it, so **nothing here has
//! been run against a validator**: the crate carries its own reference
//! verifier ([`verify_typed_signature`]) and its tests are the only check.
//! The proposal may change, and these parts are the least settled:
//!
//! - **The transaction id.** [`TransactionId`] is `sha256(message)`, the
//!   leading option of the proposal's companion discussion (#763), which is
//!   not decided.
//! - **The scheme list.** [`SignatureScheme`] has the two the proposal
//!   enables. An unknown scheme fails to parse.
//! - **The key derivation** of [`MlDsa44Keypair::from_seed`], which the
//!   proposal recommends and validators do not enforce.
//!
//! # What is reused and what is this crate's
//!
//! The API has the shape of `solana_message::v1` and
//! `solana_transaction::versioned::VersionedTransaction`, so that call sites
//! move over if the SDK ships v2.
//!
//! - **Reused from `solana-message`**: the whole message body.
//!   [`v2::Message`] wraps `v1::Message` and uses its compiler, encoder,
//!   decoder, `validate` and `TransactionConfig` unchanged, since the
//!   proposal says every field but `Signatures` is encoded and sanitized as
//!   in v1. Only the version byte and the size limit are replaced.
//! - **Adapted from `solana-transaction`** (Apache-2.0): the signer matching
//!   of [`Transaction::try_new`], the signature count rules of
//!   [`Transaction::sanitize`], and [`Transaction::uses_durable_nonce`].
//! - **This crate's own**: the typed signature encoding, typed signer
//!   addresses, the transaction reader and writer, the signature
//!   verification, the byte-level [`TransactionView`] (which finds the end
//!   of the message with a scan of its own, checked against v1's parser
//!   every time a transaction is deserialized), and the signers.
//!
//! # Signing
//!
//! ```
//! use solana_address::Address;
//! use solana_hash::Hash;
//! use solana_instruction::{AccountMeta, Instruction};
//! use typed_transaction::{v2, MlDsa44Keypair, Transaction};
//!
//! let payer = MlDsa44Keypair::from_seed(&[7; 32])?;
//! let instruction = Instruction::new_with_bytes(
//!     Address::new_from_array([9; 32]),
//!     &[1, 2, 3],
//!     vec![AccountMeta::new(payer.address(), true)],
//! );
//! let message = v2::Message::try_compile(&payer.address(), &[instruction], Hash::default())?;
//!
//! let transaction = Transaction::try_new(message, &[&payer])?;
//! let wire = transaction.serialize();
//!
//! let read = Transaction::deserialize(&wire)?;
//! read.sanitize()?;
//! assert!(read.verify());
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! An unsigned transaction holds each signer's scheme already, and for
//! ML-DSA-44 its bump and public key, because they fix the entry's length:
//! see [`Transaction::new_unsigned`] and [`write_signature`].

mod address;
mod error;
mod scheme;
mod signature;
mod signer;
mod transaction;
pub mod v2;
mod wire;

#[cfg(test)]
mod tests;

pub use address::{create_typed_signer_address, find_typed_signer_address, TYPED_SIGNER_SEED};
pub use error::Error;
pub use scheme::SignatureScheme;
pub use signature::{
    verify_typed_signature, MlDsa44Signature, SignerDescription, TypedSignature,
    ML_DSA_44_PUBLIC_KEY_LEN, ML_DSA_44_SIGNATURE_LEN,
};
pub use signer::{
    derive_ml_dsa_44_xi, MlDsa44Keypair, TypedSigner, ML_DSA_44_KEY_DERIVE_DOMAIN,
    ML_DSA_44_PRIVATE_KEY_LEN,
};
pub use transaction::{Transaction, TransactionId};
pub use wire::{write_signature, SignatureEntry, TransactionView};

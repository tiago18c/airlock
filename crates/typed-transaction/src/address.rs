//! Typed signer addresses: the 32-byte address of a signer whose scheme is
//! not Ed25519, derived from its scheme, public key and a bump.
//!
//! ```text
//! create_program_address(
//!     &[b"typed-signer", &[scheme], &sha256(public_key), &[bump]],
//!     &system_program::ID,
//! )
//! ```
//!
//! which is `sha256("typed-signer" || scheme || sha256(public_key) || bump ||
//! system_program::ID || "ProgramDerivedAddress")`, refused when it is a
//! point of the Ed25519 curve.

use sha2::{Digest, Sha256};
use solana_address::Address;
use solana_sdk_ids::system_program;

use crate::{Error, SignatureScheme};

/// The first seed of every typed signer address.
pub const TYPED_SIGNER_SEED: &[u8] = b"typed-signer";

fn check(scheme: SignatureScheme, public_key: &[u8]) -> Result<[u8; 32], Error> {
    if !scheme.has_typed_signer_address() {
        return Err(Error::NoTypedSignerAddress);
    }
    if public_key.len() != scheme.public_key_len() {
        return Err(Error::InvalidLength("public key"));
    }
    Ok(Sha256::digest(public_key).into())
}

/// The typed signer address of `public_key` under `scheme` at `bump`.
///
/// Fails with [`Error::InvalidBump`] when the address would be on the Ed25519
/// curve: such an address is also an Ed25519 public key, and whoever finds
/// its private key signs for it with scheme `0x00`.
///
/// A validator accepts any bump that passes, canonical or not.
pub fn create_typed_signer_address(
    scheme: SignatureScheme,
    public_key: &[u8],
    bump: u8,
) -> Result<Address, Error> {
    let key_hash = check(scheme, public_key)?;
    let address = Address::create_program_address(
        &[TYPED_SIGNER_SEED, &[scheme.id()], &key_hash, &[bump]],
        &system_program::ID,
    )
    .map_err(|_| Error::InvalidBump)?;
    // `create_program_address` has refused a curve point already. The
    // proposal states the check, so it is stated here too.
    if address.is_on_curve() {
        return Err(Error::InvalidBump);
    }
    Ok(address)
}

/// The typed signer address of `public_key` under `scheme` at its canonical
/// bump, the largest in `[0, 255]` that gives an address off the curve, and
/// that bump. Signers should use this one, so funds are not split across the
/// addresses other bumps give.
pub fn find_typed_signer_address(
    scheme: SignatureScheme,
    public_key: &[u8],
) -> Result<(Address, u8), Error> {
    let key_hash = check(scheme, public_key)?;
    Address::try_find_program_address(
        &[TYPED_SIGNER_SEED, &[scheme.id()], &key_hash],
        &system_program::ID,
    )
    .ok_or(Error::NoValidBump)
}

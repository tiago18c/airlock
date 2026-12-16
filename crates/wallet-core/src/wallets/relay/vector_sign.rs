//! Signing the `Verify`s of a transaction for the Vector accounts whose keys
//! this device holds, and taking in signatures made on other devices.
//!
//! Every account signs the one message the transaction and every signer's
//! nonce make, and only once it has recomputed it and found it is the one
//! the `Verify`s name. Three rules decide what a key here signs, beyond
//! whether its `Verify` is still empty:
//!
//! - A hash-based key signs last. Each signature spends a leaf, so it waits until every other account of the advance
//!   has signed, or signs in the same press.
//! - A hash-based key signs only as the key the account holds now. After a
//!   rotation lands, the next key has to be installed first.
//! - A transaction that moves an XMSS account to another XMSS key, by a
//!   `Migrate` it runs as the account, is signed only when that key is the
//!   one this device made for it. The device that builds the transaction
//!   chooses the next key, and the device that holds the key does not take
//!   its word for it. An XMSS `Verify` carries the leaf after the one it
//!   signs with, so the transaction fixes that leaf.

use super::vector::{
    message_of, migration_of, slots, update_of, write, AuthContext, VectorContext,
};
use super::*;
use crate::wallets::vector::{
    commitment, moved, read_advance, salt_of_signature, verify, SchemeId, VectorError, VectorKey,
    XmssRetryCache,
};
use std::collections::HashMap;

/// Sign every open `Verify` whose account one of `keys` signs for, over the
/// message the transaction and the nonces `ctx` gives make. A transaction
/// with nothing for them comes back unchanged.
pub fn sign_vector_authorizations(
    wire: &[u8],
    keys: &[VectorKey],
    ctx: &AuthContext,
) -> Result<Authorized, SignError> {
    sign_vector_authorizations_in(wire, keys, ctx, None)
}

/// One account that signs now, with the scheme its `Verify` is by.
struct Now {
    slot: AuthoritySlot,
    scheme: Option<SchemeId>,
}

/// The accounts of `held` that sign `tx` now, and the message they sign:
/// their `Verify` is empty, and a hash-based account is not held back to
/// sign last. The message needs every signer's nonce, so one that `ctx`
/// does not hold is an error, and so is a message other than the one the
/// `Verify`s name.
fn signing_now(
    tx: &DecodedTx,
    held: &[Pubkey],
    ctx: &AuthContext,
) -> Result<(Vec<Now>, [u8; 32]), SignError> {
    // The Vector message covers each `Execute`'s signature, so those
    // authorities have to sign first.
    if super::submit::slots(tx).iter().any(|slot| !slot.signed) {
        return Ok((Vec::new(), [0; 32]));
    }
    let Ok(read) = read_advance(&tx.native_instructions()) else {
        return Ok((Vec::new(), [0; 32]));
    };
    let scheme_of = |account: &Pubkey| {
        read.signer(account)
            .and_then(|signer| signer.scheme)
            .or_else(|| ctx.of(account).map(|known| known.scheme))
    };
    let all = slots(tx, ctx);
    let open: Vec<&AuthoritySlot> = all
        .iter()
        .filter(|slot| !slot.signed && held.contains(&slot.address))
        .collect();
    let stateful =
        |slot: &AuthoritySlot| scheme_of(&slot.address).is_some_and(SchemeId::is_stateful);
    // Every other account has signed, with nothing known against it, or
    // signs in this press.
    let others_in = |slot: &AuthoritySlot| {
        all.iter()
            .filter(|other| other.address != slot.address)
            .all(|other| {
                (other.signed && other.verified != Some(false))
                    || open.iter().any(|mine| mine.address == other.address)
            })
    };
    let ready: Vec<Now> = open
        .iter()
        .copied()
        .filter(|slot| !stateful(slot) || others_in(slot))
        .map(|slot| Now {
            slot: *slot,
            scheme: scheme_of(&slot.address),
        })
        .collect();
    if ready.is_empty() {
        return Ok((Vec::new(), [0; 32]));
    }
    Ok((ready, message_of(tx, ctx)?))
}

/// What one account signs in a transaction now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToSign {
    /// The message every signer of the transaction signs.
    pub digest: [u8; 32],
    /// The update of its state its `Verify` carries: empty for a scheme
    /// that keeps its key, and for XMSS the lowest leaf that may sign after
    /// (u32 LE).
    pub update: Vec<u8>,
    /// What a `Migrate` of the account the transaction runs as the account
    /// names: the new key's verifier and commitment. `None` when it keeps
    /// its key.
    pub migrates_to: Option<(Pubkey, Vec<u8>)>,
}

/// What each account of `held` signs in `wire` now, by the rules of
/// [`sign_vector_authorizations`]. What a hash-based key is about to sign is
/// recorded from this before it signs, and nothing else is.
pub fn to_sign_now(
    wire: &[u8],
    held: &[Pubkey],
    known: &[VectorContext],
) -> HashMap<Pubkey, ToSign> {
    let Ok(tx) = decode_v1_like_transaction(wire) else {
        return HashMap::new();
    };
    let instructions = tx.native_instructions();
    signing_now(&tx, held, &AuthContext { vector: known })
        .map(|(now, digest)| {
            now.into_iter()
                .map(|now| {
                    let update = update_of(&tx, &now.slot).to_vec();
                    let migrates_to = migration_of(&instructions, &now.slot.address);
                    (
                        now.slot.address,
                        ToSign {
                            digest,
                            update,
                            migrates_to,
                        },
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The message each account of `held` signs in `wire` now: [`to_sign_now`]
/// without the next keys.
pub fn digests_to_sign(
    wire: &[u8],
    held: &[Pubkey],
    known: &[VectorContext],
) -> HashMap<Pubkey, [u8; 32]> {
    to_sign_now(wire, held, known)
        .into_iter()
        .map(|(account, to_sign)| (account, to_sign.digest))
        .collect()
}

/// The leaf an XMSS `Verify` that carries `update` has its key sign with:
/// the one before the leaf it names. `None` when it names no leaf, or leaf
/// 0, which no leaf comes before.
pub fn xmss_leaf_named(update: &[u8]) -> Option<u32> {
    let next: [u8; 4] = update.try_into().ok()?;
    u32::from_le_bytes(next).checked_sub(1)
}

/// Refuse to sign for `key`'s account when `migrates_to`, what a `Migrate`
/// of it in the transaction names, hands an XMSS account to an XMSS key
/// this device did not make, when its `Verify`'s `update` is not one its
/// verifier can take, or when a hash-based key here is not the one the
/// account holds now. Checked before anything is recorded for a hash-based
/// key, and again when it signs.
///
/// An XMSS `Verify` carries the leaf after the one it signs with. A move to
/// a key of another scheme is the person's to approve, as any `Migrate`
/// is: the review says it replaces the key.
pub fn refuse_handover(
    update: &[u8],
    migrates_to: Option<&(Pubkey, Vec<u8>)>,
    key: &VectorKey,
    ctx: &AuthContext,
) -> Result<(), VectorError> {
    let scheme = key.signer.scheme();
    let current = key.signer.key();
    match scheme {
        SchemeId::Xmss => {
            if xmss_leaf_named(update).is_none() {
                return Err(VectorError::BadNextKey {
                    scheme: scheme.label(),
                });
            }
            if let Some((verifier, named)) = migrates_to {
                let ours = key
                    .next_key
                    .as_deref()
                    .and_then(|next| commitment(SchemeId::Xmss, next).ok());
                if *verifier == SchemeId::Xmss.verifier()
                    && ours.is_none_or(|ours| ours.as_slice() != named.as_slice())
                {
                    return Err(VectorError::RotatesElsewhere(key.account));
                }
            }
        }
        SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Mayo2 => {
            return Ok(())
        }
    }
    let held = ctx.of(&key.account).and_then(|known| known.key.as_deref());
    if held.is_some_and(|held| held != current) {
        return Err(VectorError::NotCurrentKey(key.account));
    }
    Ok(())
}

/// Refuse to sign for `key`'s account when the chain, as `ctx` has it,
/// takes no signature for it ([`CannotSign`](super::CannotSign)), or when what `ctx` says it
/// verifies with now is not `key`: the program's `Migrate` moved it to
/// another scheme, or to another key of a scheme whose key never changes.
/// Nothing this key signs can land for it then, and the transaction was
/// built for an account that is no longer there.
pub(crate) fn refuse_moved(key: &VectorKey, ctx: &AuthContext) -> Result<(), VectorError> {
    let Some(known) = ctx.of(&key.account) else {
        return Ok(());
    };
    let scheme = key.signer.scheme();
    // What the chain was read to say, for every scheme: moved, to a scheme
    // this build may not know, or still being created.
    if let Some(why) = known.cannot_sign {
        return Err(why.error(scheme));
    }
    if known.scheme != scheme {
        return Err(moved(scheme, Some(known.scheme)));
    }
    let other_key = known
        .key
        .as_deref()
        .is_some_and(|held| held != key.signer.key().as_slice());
    if !scheme.is_stateful() && other_key {
        return Err(moved(scheme, Some(scheme)));
    }
    Ok(())
}

/// [`sign_vector_authorizations`], remembering XMSS salts in `cache` so a
/// retry over the same message reuses the leaf.
pub fn sign_vector_authorizations_in(
    wire: &[u8],
    keys: &[VectorKey],
    ctx: &AuthContext,
    mut cache: Option<&mut XmssRetryCache>,
) -> Result<Authorized, SignError> {
    let tx = decode(wire)?;
    // An account the chain says was moved is refused first: it may have no
    // nonce to sign over, and nothing signed for it can land. Only a key
    // whose `Verify` is of its scheme: any other is refused below, as not
    // the transaction's.
    if let Ok(read) = read_advance(&tx.native_instructions()) {
        for signer in &read.signers {
            let ours = keys.iter().find(|key| {
                key.account == signer.account && signer.scheme == Some(key.signer.scheme())
            });
            if let Some(key) = ours {
                refuse_moved(key, ctx)?;
            }
        }
    }
    let held: Vec<Pubkey> = keys.iter().map(|key| key.account).collect();
    let (now, message) = signing_now(&tx, &held, ctx)?;
    if now.is_empty() {
        return Ok(Authorized {
            wire: tx.wire.clone(),
            signed: 0,
            dropped: 0,
        });
    }
    let mut filled = Vec::new();
    for Now { slot, scheme } in &now {
        let Some(key) = keys.iter().find(|key| key.account == slot.address) else {
            continue;
        };
        let (start, len) = slot.place.ok_or(VectorError::AdvanceMismatch)?;
        // The `Verify` is by the verifier of this key's scheme, with room
        // for its signature.
        if *scheme != Some(key.signer.scheme()) || len != key.signer.scheme().signature_len() {
            return Err(VectorError::AdvanceMismatch.into());
        }
        let update = update_of(&tx, slot);
        let migrates_to = migration_of(&tx.native_instructions(), &slot.address);
        refuse_handover(update, migrates_to.as_ref(), key, ctx)?;
        let signature = match key.signer.scheme() {
            SchemeId::Xmss => {
                // What was recorded before signing is what signs, or nothing:
                // the transaction may have changed since.
                if key.reserved_for.is_some_and(|reserved| reserved != message) {
                    return Err(VectorError::NotReserved(slot.address).into());
                }
                let cached = cache
                    .as_ref()
                    .and_then(|cache| cache.get(&slot.address, &message))
                    .map(|cached| (cached.leaf, Some(cached.salt)));
                let (leaf, salt) = match (key.leaf, key.salt, cached) {
                    (Some(leaf), Some(salt), _) => (leaf, Some(salt)),
                    (_, _, Some(cached)) => cached,
                    (Some(leaf), None, None) => (leaf, None),
                    (None, _, None) => return Err(VectorError::NotReserved(slot.address).into()),
                };
                // An XMSS key signs with the leaf the transaction names, and
                // no other: the verifier refuses any other, and a leaf
                // reserved for another is not this one's.
                let named = xmss_leaf_named(update);
                if named != Some(leaf) {
                    return Err(VectorError::NotReserved(slot.address).into());
                }
                let signature = match salt {
                    Some(salt) => key.signer.sign_leaf_with_salt(leaf, &message, &salt)?,
                    None => key.signer.sign_leaf(leaf, &message)?,
                };
                if let (Some(cache), Some(salt)) = (
                    cache.as_mut(),
                    salt_of_signature(key.signer.scheme(), &signature),
                ) {
                    cache.remember(slot.address, leaf, message, salt);
                }
                signature
            }
            SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Mayo2 => {
                key.signer.sign(&message)?
            }
        };
        filled.push((slot.instruction, start, signature));
    }
    let signed = filled.len();
    let (wire, dropped) = rebuild(&tx, |message| {
        for (instruction, start, signature) in &filled {
            write(message, *instruction, *start, signature)?;
        }
        Ok(())
    })?;
    Ok(Authorized {
        wire,
        signed,
        dropped,
    })
}

/// Write a signature for `account`, made on another device at `nonce`,
/// into its `Verify`.
///
/// The nonce has to be the one `ctx` holds for the account, when it holds
/// one: a signature at another nonce cannot land. With the account's key
/// and every other signer's nonce in `ctx` too, the message is made again,
/// refused when the `Verify`s name another, and the signature is checked
/// against it before it is written.
pub fn insert_vector_signature(
    wire: &[u8],
    account: &Pubkey,
    nonce: &[u8; 32],
    signature: &[u8],
    ctx: &AuthContext,
) -> Result<Authorized, SignError> {
    let tx = decode(wire)?;
    if super::submit::slots(&tx).iter().any(|slot| !slot.signed) {
        return Err(SignError::Message(
            "the programmatic authorities have to sign before the Vector key".into(),
        ));
    }
    let slot = slots(&tx, ctx)
        .into_iter()
        .find(|slot| slot.address == *account)
        .ok_or_else(|| {
            SignError::Message("this account is not an authority of this transaction".into())
        })?;
    let (start, len) = slot
        .place
        .ok_or_else(|| SignError::Message("this account's Verify cannot be read".into()))?;
    if signature.len() != len {
        return Err(SignError::Message(format!(
            "this account's signature is {len} bytes, and this one is {}",
            signature.len()
        )));
    }
    if let Some(known) = ctx.of(account) {
        if known.nonce.is_some_and(|current| current != *nonce) {
            return Err(SignError::Message(
                "this was signed at another nonce than the account holds now: it has acted since. Rebuild the transaction."
                    .into(),
            ));
        }
    }
    // The context, with the nonce the signature was made at.
    let mut known: Vec<VectorContext> = ctx.vector.to_vec();
    match known.iter_mut().find(|known| known.account == *account) {
        Some(entry) => entry.nonce = Some(*nonce),
        None => {
            let scheme = read_advance(&tx.native_instructions())?
                .signer(account)
                .and_then(|signer| signer.scheme);
            if let Some(scheme) = scheme {
                known.push(VectorContext {
                    account: *account,
                    scheme,
                    nonce: Some(*nonce),
                    key: None,
                    leaf_floor: 0,
                    cannot_sign: None,
                });
            }
        }
    }
    let with_nonce = AuthContext { vector: &known };
    let identity = with_nonce.of(account).and_then(VectorContext::identity);
    if let (Some(identity), Some(scheme)) = (identity, with_nonce.of(account).map(|k| k.scheme)) {
        match message_of(&tx, &with_nonce) {
            Ok(message) => verify(
                scheme,
                &identity,
                &message,
                update_of(&tx, &slot),
                signature,
            )?,
            // Another signer's nonce is not known here: the signature is
            // written as it is, and checked by whoever knows them.
            Err(SignError::NoNonce(_)) => {}
            Err(err) => return Err(err),
        }
    }
    let (wire, dropped) = rebuild(&tx, |message| {
        write(message, slot.instruction, start, signature)
    })?;
    Ok(Authorized {
        wire,
        signed: 1,
        dropped,
    })
}

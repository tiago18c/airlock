//! The authorization of the Vector program: one `Verify` per Vector account
//! the transaction acts as, each by the account's verifier program and
//! holding its signature, then one `Advance` that lists them, then a
//! `Passthrough` for each run of instructions they sign.
//!
//! Every account signs one message: the transaction without its `Verify`s,
//! then every signer's nonce and what its `Verify` names next. Each
//! `Verify` names that message as an account, so a device that signs
//! recomputes it from the transaction and every signer's nonce, and refuses
//! when it is not the one the transaction names: a nonce that moved, or a
//! transaction changed since it was built.
//!
//! Where each signature goes is in the transaction itself: a `Verify` holds
//! a flag, the next key when there is one (as long as its verifier's
//! identity), then the signature. Its verifier is the account's scheme.

use super::*;
use crate::transport::handoff::SignatureObject;
use crate::transport::protocol::ContextAuthorization;
use crate::wallets::vector::{
    advance_accounts, advance_message, demoted_writable, must_rotate, read_advance,
    stored_identity_shared, verify, xmss_next_key, ReadAdvance, SchemeId, VectorError,
};
use solana_instruction::Instruction;

/// What this device knows of one Vector account beyond the transaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VectorContext {
    pub account: Pubkey,
    pub scheme: SchemeId,
    /// What its next signature has to be made over, when known: read from
    /// the chain, or from the note of the device that did. Every signer of
    /// a transaction needs the nonce of every other.
    pub nonce: Option<[u8; 32]>,
    /// The key that verifies its signatures, as its holder has it, when
    /// known: the one the account keeps, or the one a wallet record was made
    /// with.
    pub key: Option<Vec<u8>>,
    /// For a key that signs once per leaf, the lowest leaf the chain still
    /// accepts. Zero otherwise.
    pub leaf_floor: u32,
    /// Why the chain, as read, takes no signature for the account now,
    /// whoever holds its key. `None` when nothing was read that says so,
    /// as from a note.
    pub cannot_sign: Option<CannotSign>,
}

/// Why the chain takes no signature for a Vector account now, whoever holds
/// its key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CannotSign {
    /// The program's `Migrate` moved it, finished or not, to a key its
    /// address was not made for, of the scheme `now` (`None`: a verifier
    /// this build does not know).
    Moved { now: Option<SchemeId> },
    /// The program has not finished creating it: not every `Initialize` of
    /// its own key landed.
    Unfinished,
}

impl CannotSign {
    /// What signing for the account says, for a key of `scheme`.
    pub fn error(self, scheme: SchemeId) -> VectorError {
        match self {
            Self::Moved { now } => crate::wallets::vector::moved(scheme, now),
            Self::Unfinished => VectorError::Unfinished,
        }
    }
}

impl VectorContext {
    /// The key that signs for this account, as a Solana address, when it is
    /// one: Ed25519's Initialize key is a 32-byte pubkey. Other schemes keep
    /// a different shape and stay off this chip.
    pub fn signing_pubkey(&self) -> Option<Pubkey> {
        let key = self.key.as_ref()?;
        match self.scheme {
            SchemeId::Ed25519 if key.len() == 32 => {
                Some(Pubkey::new_from_array(key.as_slice().try_into().ok()?))
            }
            SchemeId::Ed25519
            | SchemeId::Falcon512
            | SchemeId::MlDsa44
            | SchemeId::Xmss
            | SchemeId::Mayo2 => None,
        }
    }

    /// What the account stores now, as its verifier reads it, when the key
    /// is known: for XMSS the key with the leaf floor. An ML-DSA-44 or
    /// MAYO-2 one is computed once for its key and shared after that
    /// ([`stored_identity_shared`]).
    pub fn identity(&self) -> Option<std::sync::Arc<[u8]>> {
        let key = self.key.as_deref()?;
        match self.scheme {
            SchemeId::Xmss => xmss_next_key(key, self.leaf_floor).ok().map(Into::into),
            SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Mayo2 => {
                stored_identity_shared(self.scheme, key).ok()
            }
        }
    }

    /// What a context note carries of this account: nonce and leaf floor,
    /// and never the key. The scheme is in the transaction.
    pub fn for_note(&self) -> Option<ContextAuthorization> {
        Some(ContextAuthorization {
            account: self.account.to_bytes(),
            nonce: self.nonce?,
            leaf_floor: self.leaf_floor,
        })
    }

    /// What a context note said of an account of `tx`. The key is not in
    /// the note, and the scheme is the verifier of the account's `Verify` in
    /// `tx`: `None` when `tx` has no `Verify` for the account, or one by a
    /// verifier this build does not know.
    pub fn from_note(authorization: &ContextAuthorization, tx: &DecodedTx) -> Option<Self> {
        let read = read_advance(&tx.native_instructions()).ok()?;
        Self::from_note_in(authorization, &read)
    }

    fn from_note_in(authorization: &ContextAuthorization, read: &ReadAdvance) -> Option<Self> {
        let account = Pubkey::new_from_array(authorization.account);
        Some(Self {
            account,
            scheme: read.signer(&account)?.scheme?,
            nonce: Some(authorization.nonce),
            key: None,
            leaf_floor: authorization.leaf_floor,
            cannot_sign: None,
        })
    }
}

/// The authorization entries a context note carries for `known`.
pub fn authorizations_for_note(known: &[VectorContext]) -> Vec<ContextAuthorization> {
    known.iter().filter_map(VectorContext::for_note).collect()
}

/// What a context note says of the Vector accounts of `tx`: one entry for
/// each authorization of an account `tx` has a `Verify` for.
pub fn notes_for(tx: &DecodedTx, authorizations: &[ContextAuthorization]) -> Vec<VectorContext> {
    let Ok(read) = read_advance(&tx.native_instructions()) else {
        return Vec::new();
    };
    authorizations
        .iter()
        .filter_map(|authorization| VectorContext::from_note_in(authorization, &read))
        .collect()
}

/// Lay what a context note says of the Vector accounts of `tx` over what
/// `known` already holds. The note gives the nonce and leaf floor; the key,
/// when `known` has one, stays. `recorded` answers the scheme of a Vector
/// wallet of this device at an address.
///
/// The scheme is the verifier `tx` names for each account. It decides how
/// the account signs, whether it signs last and whether it spends a leaf,
/// so a transaction that names another verifier than the wallet here has,
/// or than what was read before, is refused whole, and `known` is left as
/// it was. An authorization for an account `tx` does not advance is left
/// out.
pub fn overlay_note(
    known: &mut Vec<VectorContext>,
    tx: &DecodedTx,
    authorizations: &[ContextAuthorization],
    recorded: impl Fn(&Pubkey) -> Option<SchemeId>,
) -> Result<(), VectorError> {
    let mut merged = known.clone();
    for from_note in notes_for(tx, authorizations) {
        let expected = merged
            .iter()
            .find(|known| known.account == from_note.account)
            .map(|known| known.scheme)
            .or_else(|| recorded(&from_note.account));
        if expected.is_some_and(|scheme| scheme != from_note.scheme) {
            return Err(VectorError::NoteScheme(from_note.account));
        }
        match merged
            .iter_mut()
            .find(|known| known.account == from_note.account)
        {
            Some(existing) => {
                existing.nonce = from_note.nonce;
                existing.leaf_floor = from_note.leaf_floor;
            }
            None => merged.push(from_note),
        }
    }
    *known = merged;
    Ok(())
}

/// What signing or checking an authorization needs beyond the transaction.
#[derive(Clone, Copy, Debug, Default)]
pub struct AuthContext<'a> {
    pub vector: &'a [VectorContext],
}

impl AuthContext<'_> {
    pub fn of(&self, account: &Pubkey) -> Option<&VectorContext> {
        self.vector.iter().find(|known| known.account == *account)
    }
}

/// The nonce each signer of `read` signs over, in its order, from `ctx`.
/// The first account whose nonce `ctx` does not hold is the error, and an
/// account that signs over a nonce account of its own is refused: this app
/// makes none and does not read their nonces.
pub(super) fn nonces_of(read: &ReadAdvance, ctx: &AuthContext) -> Result<Vec<[u8; 32]>, SignError> {
    read.signers
        .iter()
        .map(|signer| {
            if signer.nonce_account.is_some() {
                return Err(SignError::Message(format!(
                    "{} signs over a nonce account of its own, which this app does not read",
                    signer.account
                )));
            }
            ctx.of(&signer.account)
                .and_then(|known| known.nonce)
                .ok_or(SignError::NoNonce(signer.account))
        })
        .collect()
}

/// The message every Vector signer of `tx` signs, computed from the
/// transaction and every signer's nonce in `ctx`. Refused when the runtime
/// would flag an account otherwise than the message does, when a nonce is
/// not known, and when the `Verify`s name another message
/// ([`VectorError::MessageMismatch`]): then a nonce moved, or the
/// transaction changed after it was built, and a signature made now could
/// not land.
pub(super) fn message_of(tx: &DecodedTx, ctx: &AuthContext) -> Result<[u8; 32], SignError> {
    let payer = tx
        .fee_payer()
        .ok_or_else(|| SignError::Message("the transaction has no fee payer".into()))?;
    let instructions: Vec<Instruction> = tx.native_instructions();
    if let Some(key) = demoted_writable(&instructions, &payer) {
        return Err(VectorError::DemotedWritable(key).into());
    }
    let read = read_advance(&instructions)?;
    let nonces = nonces_of(&read, ctx)?;
    let message = advance_message(&instructions, &payer, &nonces)?;
    if message != read.named_message {
        return Err(VectorError::MessageMismatch.into());
    }
    Ok(message)
}

/// Every account the transaction's advance lists, each with the place of
/// its signature in its `Verify`.
pub(super) fn slots(tx: &DecodedTx, ctx: &AuthContext) -> Vec<AuthoritySlot> {
    let instructions = tx.native_instructions();
    let Ok(read) = read_advance(&instructions) else {
        return Vec::new();
    };
    // The message the signatures are checked against: the one the
    // transaction names, when it is also the one its nonces make.
    let message = tx.fee_payer().and_then(|payer| {
        let nonces = nonces_of(&read, ctx).ok()?;
        let message = advance_message(&instructions, &payer, &nonces).ok()?;
        Some((message, message == read.named_message))
    });
    read.signers
        .iter()
        .map(|signer| {
            let signed = signer.signed();
            let update = signer.update.as_deref().unwrap_or_default();
            let verified = match (signed, message, ctx.of(&signer.account), signer.scheme) {
                (true, Some((_, false)), _, _) => Some(false),
                (true, Some((message, true)), Some(known), Some(scheme)) => {
                    known.identity().map(|identity| {
                        verify(scheme, &identity, &message, update, &signer.signature).is_ok()
                    })
                }
                _ => None,
            };
            AuthoritySlot {
                instruction: signer.verify,
                authority: AuthorityId::Vector(signer.account),
                address: signer.account,
                place: Some((signer.signature_at.start, signer.signature_at.len())),
                update_len: update.len(),
                signed,
                verified,
            }
        })
        .collect()
}

/// One object per Vector signature in `tx` whose nonce `ctx` holds. Each
/// says which account it is for and at which nonce it was made.
pub fn vector_signature_objects(tx: &DecodedTx, ctx: &AuthContext) -> Vec<SignatureObject> {
    slots(tx, ctx)
        .into_iter()
        .filter(|slot| slot.signed)
        .filter_map(|slot| {
            let (start, len) = slot.place?;
            let nonce = ctx.of(&slot.address)?.nonce?;
            let signature = tx.instructions[slot.instruction]
                .data
                .get(start..start + len)?
                .to_vec();
            Some(SignatureObject {
                pubkey: slot.address,
                signed: Signed::AccountAuthorization {
                    account: slot.address.to_bytes(),
                    nonce,
                    signature,
                },
            })
        })
        .collect()
}

/// The update of `slot`'s account's state its `Verify` carries: empty for a
/// scheme whose key never changes, and for XMSS the lowest leaf that may
/// sign after (u32 LE).
pub(super) fn update_of<'a>(tx: &'a DecodedTx, slot: &AuthoritySlot) -> &'a [u8] {
    slot.place
        .and_then(|(start, _)| {
            tx.instructions[slot.instruction]
                .data
                .get(start - slot.update_len..start)
        })
        .unwrap_or_default()
}

/// The update each XMSS account of the transaction's advance carries in its
/// `Verify`, with its scheme: the lowest leaf that may sign after (u32 LE).
/// The scheme is the `Verify`'s verifier.
pub fn advance_updates(tx: &DecodedTx) -> Vec<(Pubkey, SchemeId, Vec<u8>)> {
    let Ok(read) = read_advance(&tx.native_instructions()) else {
        return Vec::new();
    };
    read.signers
        .into_iter()
        .filter_map(|signer| Some((signer.account, signer.scheme?, signer.update?)))
        .collect()
}

/// The accounts the transaction's one `Advance` lists. Empty when it has
/// none, or more than one.
pub fn vector_accounts(tx: &DecodedTx) -> Vec<Pubkey> {
    advance_accounts(&tx.native_instructions()).unwrap_or_default()
}

/// Write `signature` at `start` of the data of instruction `instruction`
/// (a `Verify`).
pub(super) fn write(
    message: &mut v1::Message,
    instruction: usize,
    start: usize,
    signature: &[u8],
) -> Result<(), SignError> {
    message
        .instructions
        .get_mut(instruction)
        .and_then(|instruction| instruction.data.get_mut(start..start + signature.len()))
        .ok_or_else(|| SignError::Message("the Verify has no room for this signature".into()))?
        .copy_from_slice(signature);
    Ok(())
}

/// `tx` after something its Vector accounts sign changed, such as a
/// `Execute` signature written in: every Vector signature is cleared, since
/// it was over another message, and the `Verify`s are made to name the new
/// message when `ctx` holds every signer's nonce. Without them the old
/// message stays named, and a Vector key asked to sign refuses until the
/// transaction is rebuilt or the nonces are known.
pub(super) fn after_change(wire: Vec<u8>, ctx: &AuthContext) -> Result<Vec<u8>, SignError> {
    let tx = decode(&wire)?;
    let instructions = tx.native_instructions();
    let Ok(read) = read_advance(&instructions) else {
        return Ok(wire);
    };
    let renamed = tx.fee_payer().and_then(|payer| {
        let nonces = nonces_of(&read, ctx).ok()?;
        advance_message(&instructions, &payer, &nonces).ok()
    });
    let named = Pubkey::new_from_array(read.named_message);
    let (wire, _) = rebuild(&tx, |message| {
        for signer in &read.signers {
            if let Some(signature) = message
                .instructions
                .get_mut(signer.verify)
                .and_then(|verify| verify.data.get_mut(signer.signature_at.clone()))
            {
                signature.fill(0);
            }
        }
        if let Some(renamed) = renamed {
            // Every `Verify` names the message through one account key, and
            // nothing else of the transaction names it.
            if let Some(key) = message.account_keys.iter_mut().find(|key| **key == named) {
                *key = Pubkey::new_from_array(renamed);
            }
        }
        Ok(())
    })?;
    Ok(wire)
}

/// An XMSS account of a transaction's advance, and the leaf of its key the
/// transaction has it sign with: its `Verify` carries the leaf after.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct XmssLeaf {
    pub account: Pubkey,
    pub leaf: u32,
    /// Its signature is in.
    pub signed: bool,
}

/// Every XMSS account of `tx`'s advance, with the leaf it signs with. An
/// XMSS key never changes in a `Verify`: a move to another key is a
/// `Migrate`, and the leaf that signs it is named the same way.
pub fn xmss_leaves(tx: &DecodedTx) -> Vec<XmssLeaf> {
    let Ok(read) = read_advance(&tx.native_instructions()) else {
        return Vec::new();
    };
    read.signers
        .iter()
        .filter_map(|signer| {
            let leaf = signed_leaf(signer)?;
            Some(XmssLeaf {
                account: signer.account,
                leaf,
                signed: signer.signed(),
            })
        })
        .collect()
}

/// The leaf an XMSS `Verify` signs with: the one before the leaf its
/// update names.
fn signed_leaf(signer: &crate::wallets::vector::ReadSigner) -> Option<u32> {
    if signer.scheme != Some(SchemeId::Xmss) {
        return None;
    }
    signer.next_leaf()?.checked_sub(1)
}

/// `tx` with the XMSS account `account` signing with leaf `leaf` of its key,
/// as the device that holds the key asked
/// ([`LeafError::LeafBelowFloor`](crate::wallets::vector::LeafError)): its
/// `Verify` carries `leaf + 1`, every `Verify` names the message that
/// makes, from the nonces in `ctx`, and every signature is cleared, since
/// each was over another message. Nothing else changes.
///
/// `ctx` should be what the chain says now: its leaf floor for `account` is
/// the lowest `leaf` may be ([`VectorError::LeafBelowChain`]), and it has
/// to hold every signer's nonce. The last leaves are kept for a rotation
/// ([`VectorError::LeafKeptForRotation`]), as a rebuild keeps them, unless
/// the transaction is that rotation.
pub fn name_xmss_leaf(
    tx: &DecodedTx,
    ctx: &AuthContext,
    account: &Pubkey,
    leaf: u32,
) -> Result<Vec<u8>, SignError> {
    let instructions = tx.native_instructions();
    let read = read_advance(&instructions)?;
    let signer = read
        .signer(account)
        .ok_or(VectorError::NoLeafNamed(*account))?;
    signed_leaf(signer).ok_or(VectorError::NoLeafNamed(*account))?;
    let known = ctx.of(account).ok_or(SignError::NoNonce(*account))?;
    if leaf < known.leaf_floor {
        return Err(VectorError::LeafBelowChain {
            account: *account,
            leaf,
            lowest: known.leaf_floor,
        }
        .into());
    }
    if must_rotate(leaf) && !migrates(&instructions, account) {
        return Err(VectorError::LeafKeptForRotation {
            account: *account,
            leaf,
        }
        .into());
    }
    // Every signer's nonce, before anything is changed: without them the
    // message cannot be named again.
    nonces_of(&read, ctx)?;
    let next = super::xmss_keep(leaf)?;
    let at = signer.signature_at.start - next.len()..signer.signature_at.start;
    let (wire, _) = rebuild(tx, |message| {
        message
            .instructions
            .get_mut(signer.verify)
            .and_then(|verify| verify.data.get_mut(at))
            .ok_or_else(|| SignError::Message("the Verify has no room for its next leaf".into()))?
            .copy_from_slice(&next);
        Ok(())
    })?;
    after_change(wire, ctx)
}

/// The transaction runs a `Migrate` of `account` as the account itself: it
/// moves the account to another key.
pub(crate) fn migrates(instructions: &[solana_instruction::Instruction], account: &Pubkey) -> bool {
    migration_of(instructions, account).is_some()
}

/// What the transaction's `Migrate` of `account`, run as the account
/// itself, names: the new key's verifier, and its commitment,
/// `SHA256(verifier || key)`. `None` when it runs none.
pub fn migration_of(
    instructions: &[solana_instruction::Instruction],
    account: &Pubkey,
) -> Option<(Pubkey, Vec<u8>)> {
    use crate::wallets::vector::{
        parse_passthrough, MIGRATE_DISCRIMINATOR, PASSTHROUGH_DISCRIMINATOR, PROGRAM_ID,
    };
    instructions
        .iter()
        .filter(|instruction| {
            instruction.program_id == PROGRAM_ID
                && instruction.data.first() == Some(&PASSTHROUGH_DISCRIMINATOR)
        })
        .filter_map(|instruction| parse_passthrough(instruction).ok())
        .filter(|passthrough| {
            passthrough
                .signers
                .iter()
                .any(|signer| signer.account == *account && !signer.system)
        })
        .flat_map(|passthrough| passthrough.instructions)
        .find_map(|inner| {
            let migrates = inner.program_id == PROGRAM_ID
                && inner.data.first() == Some(&MIGRATE_DISCRIMINATOR)
                && inner.accounts.first().map(|meta| meta.pubkey) == Some(*account);
            let verifier = inner.accounts.get(1)?.pubkey;
            migrates.then(|| Some((verifier, inner.data.get(3..)?.to_vec())))?
        })
}

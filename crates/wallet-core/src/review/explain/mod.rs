//! Second pass over a decoded v1 transaction: what each instruction means,
//! read from the IDL stored for its program. An instruction with no IDL, or
//! that its IDL cannot parse, is left as raw accounts and bytes.
//!
//! Some instructions carry other instructions in their data: a programmatic
//! signer's `Execute`, a transaction stored for a
//! Squads vault, what a Squads clear signing check says a proposal holds, a
//! Vector `Passthrough`, a transaction added to a Realms proposal, a token
//! program's `Batch`. Those are opened and explained the same way, level by
//! level. [`super::carriers`] lists what carries instructions, opened or not.
//! Each opens from its own bytes. What a Vector advance does to a hash-based
//! key is read from the `Verify` of each account, which its verifier names.

use crate::idl::catalog::{IdlCatalog, IdlCheck, IdlOrigin};
use crate::tx::decode::DecodedTx;
use crate::units::group_thousands;
use crate::wallets::programmatic::{
    programmatic_signer_address, Submission, SubmitRole, ED25519_SIGNER_PROGRAM_ID,
};
use crate::wallets::squads::{ProposalCheck, StoredTransaction, SyncExecution};
use crate::wallets::vector::{
    advance_valid_until, parse_passthrough, INITIALIZE_DISCRIMINATOR, MIGRATE_DISCRIMINATOR,
    NEVER_EXPIRES, PASSTHROUGH_DISCRIMINATOR, PROGRAM_ID,
};
use codama_dynamic_client::{
    get_instruction_display, required_accounts_for_display, IntentBody, IntentSpan, ProgramClient,
};
use codama_nodes::Node;
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;
use std::collections::HashMap;
use std::sync::Arc;

mod realms;
mod token_batch;
mod types;

pub use types::*;

#[cfg(test)]
mod tests;

/// One parsed client and its checksum per program, for the length of one explanation.
type Clients = HashMap<Pubkey, Option<(Arc<ProgramClient>, [u8; 32], IdlOrigin)>>;

/// How many levels of instructions inside instructions are opened.
const MAX_DEPTH: usize = 4;

fn is_vector_passthrough(instruction: &Instruction) -> bool {
    instruction.program_id == PROGRAM_ID
        && instruction.data.first() == Some(&PASSTHROUGH_DISCRIMINATOR)
}

/// What the transaction does to the key of each Vector account it runs as:
/// a `Migrate` that a `Passthrough` runs as the account itself names
/// another key for it, which takes the account over once its `Initialize`
/// lands. An XMSS account that moves to its next leaf keeps its key, which
/// changes nothing a person needs to see.
fn key_changes(tx: &DecodedTx) -> HashMap<Pubkey, NextKey> {
    let mut changes = HashMap::new();
    for instruction in tx.native_instructions() {
        if !is_vector_passthrough(&instruction) {
            continue;
        }
        let Ok(passthrough) = parse_passthrough(&instruction) else {
            continue;
        };
        for signer in passthrough.signers.iter().filter(|signer| !signer.system) {
            for inner in &passthrough.instructions {
                let migrates = inner.program_id == PROGRAM_ID
                    && inner.data.first() == Some(&MIGRATE_DISCRIMINATOR)
                    && inner.accounts.first().map(|meta| meta.pubkey) == Some(signer.account);
                if let (true, Some(named)) = (migrates, inner.data.get(3..)) {
                    changes.insert(signer.account, NextKey::Replaces(named.to_vec()));
                }
            }
        }
    }
    changes
}

/// The instructions `instruction` carries in its data, if it is one of the
/// kinds this app can open. `changes` are what the transaction's `Advance`
/// does to the keys of the accounts a `Passthrough` runs as.
fn open_instruction(
    instruction: &Instruction,
    changes: &HashMap<Pubkey, NextKey>,
) -> Option<(InnerKind, Vec<Instruction>)> {
    if instruction.program_id == ED25519_SIGNER_PROGRAM_ID {
        let submission = Submission::parse(instruction)?;
        let nonce = submission.nonce();
        let mut authorities = Vec::new();
        let mut forwarded = Vec::new();
        for signer in &submission.signers {
            match signer.role {
                SubmitRole::Authority { signed, .. } => authorities.push(AuthorizingKey {
                    authority: signer.pubkey,
                    address: programmatic_signer_address(&signer.pubkey),
                    signed,
                }),
                SubmitRole::Forwarded => forwarded.push(signer.pubkey),
            }
        }
        return Some((
            InnerKind::Authorization {
                authorities,
                forwarded,
                nonce_account: nonce.account,
                nonce_authority: nonce.authority,
                nonce_value: nonce.value,
            },
            submission.instructions(),
        ));
    }
    if let Some(stored) = StoredTransaction::parse(instruction) {
        return Some((
            InnerKind::SquadsTransaction {
                vault: stored.vault,
                vault_index: stored.vault_index,
            },
            stored.instructions,
        ));
    }
    if let Some(sync) = SyncExecution::parse(instruction) {
        return Some((
            InnerKind::SquadsSync {
                vault: sync.vault,
                vault_index: sync.vault_index,
                signers: sync.signers,
            },
            sync.instructions,
        ));
    }
    if let Some(check) = ProposalCheck::parse(instruction) {
        return Some((
            InnerKind::SquadsCheck {
                multisig: check.squad.address,
                transaction_index: check.transaction_index,
                vault: check.vault,
                vault_index: check.vault_index,
                member: check.member,
                action: check.action,
            },
            check.instructions,
        ));
    }
    if let Some(added) = realms::ProposalTransaction::parse(instruction) {
        return Some((
            InnerKind::ProposalTransaction {
                governance: added.governance,
                proposal: added.proposal,
                option_index: added.option_index,
                transaction_index: added.transaction_index,
            },
            added.instructions,
        ));
    }
    if let Some(batch) = token_batch::parse(instruction) {
        return Some((InnerKind::TokenBatch, batch));
    }
    if is_vector_passthrough(instruction) {
        let parsed = parse_passthrough(instruction).ok()?;
        let signers = parsed
            .signers
            .iter()
            .map(|signer| RunsAs {
                account: signer.account,
                system: signer.system.then(|| signer.address()),
                next_key: changes.get(&signer.account).cloned(),
            })
            .collect();
        return Some((InnerKind::Passthrough { signers }, parsed.instructions));
    }
    None
}

/// Every program `instructions` call, at any depth, first seen first.
fn programs_called(instructions: &[Instruction], depth: usize, out: &mut Vec<Pubkey>) {
    for instruction in instructions {
        if !out.contains(&instruction.program_id) {
            out.push(instruction.program_id);
        }
        if depth < MAX_DEPTH {
            if let Some((_, inner)) = open_instruction(instruction, &HashMap::new()) {
                programs_called(&inner, depth + 1, out);
            }
        }
    }
}

/// Programs in `tx`, at any depth, that this device has no IDL stored for.
pub fn missing_catalog_programs(store: &dyn IdlCatalog, tx: &DecodedTx) -> Vec<Pubkey> {
    let mut called = Vec::new();
    programs_called(&tx.native_instructions(), 0, &mut called);
    called.retain(|program_id| {
        !store
            .records()
            .iter()
            .any(|record| record.program_id == *program_id)
    });
    called
}

/// One line per program `tx` calls, at any depth, first seen first. It takes no
/// reading of what they do.
pub fn programs_of(store: &dyn IdlCatalog, tx: &DecodedTx, note: &DisplayNote) -> Vec<ProgramLine> {
    let mut called = Vec::new();
    programs_called(&tx.native_instructions(), 0, &mut called);
    called
        .into_iter()
        .map(|program_id| program_line(store, program_id, note))
        .collect()
}

pub fn explain_transaction(store: &dyn IdlCatalog, tx: &DecodedTx) -> ExplainedTx {
    explain_with_note(store, tx, &DisplayNote::default())
}

pub fn explain_with_note(
    store: &dyn IdlCatalog,
    tx: &DecodedTx,
    note: &DisplayNote,
) -> ExplainedTx {
    let native = tx.native_instructions();
    let programs = programs_of(store, tx, note);
    let mut clients = Clients::new();
    let changes = key_changes(tx);
    let mut instructions: Vec<ExplainedIx> = native
        .iter()
        .map(|instruction| explain_nested(store, &mut clients, instruction, note, &changes, 0))
        .collect();
    number_initialize_steps(&mut instructions);
    ExplainedTx {
        programs,
        instructions,
    }
}

/// Explain instructions that are not a transaction's own, such as the calls a
/// simulation reports one program making into another.
pub fn explain_instructions(
    store: &dyn IdlCatalog,
    instructions: &[Instruction],
) -> Vec<ExplainedIx> {
    let mut clients = Clients::new();
    let note = DisplayNote::default();
    let changes = HashMap::new();
    instructions
        .iter()
        .map(|instruction| explain_nested(store, &mut clients, instruction, &note, &changes, 0))
        .collect()
}

fn explain_nested(
    store: &dyn IdlCatalog,
    clients: &mut Clients,
    instruction: &Instruction,
    note: &DisplayNote,
    changes: &HashMap<Pubkey, NextKey>,
    depth: usize,
) -> ExplainedIx {
    let opened = (depth < MAX_DEPTH)
        .then(|| open_instruction(instruction, changes))
        .flatten();
    let inner = opened.as_ref().map(|(kind, instructions)| InnerMessage {
        kind: kind.clone(),
        instructions: instructions
            .iter()
            .map(|inner| explain_nested(store, clients, inner, note, changes, depth + 1))
            .collect(),
    });
    // A Passthrough that cannot be read must not be worded by the IDL alone:
    // that would hide what it carries from quick_sign and Summary.
    let mut idl = if is_vector_passthrough(instruction) && opened.is_none() {
        None
    } else {
        explain_one(store, clients, instruction, note)
    };
    // A batch's IDL describes none of its accounts. The instructions in it
    // name them.
    if let (Some(idl), Some((InnerKind::TokenBatch, instructions))) = (&mut idl, &opened) {
        let named: usize = instructions.iter().map(|inner| inner.accounts.len()).sum();
        idl.unnamed_accounts = instruction.accounts.len().saturating_sub(named);
    }
    ExplainedIx {
        program_id: instruction.program_id,
        accounts: instruction
            .accounts
            .iter()
            .map(|meta| meta.pubkey)
            .collect(),
        data: instruction.data.clone(),
        idl,
        inner,
    }
}

fn program_line(store: &dyn IdlCatalog, program_id: Pubkey, note: &DisplayNote) -> ProgramLine {
    match store
        .records()
        .iter()
        .find(|record| record.program_id == program_id)
    {
        Some(record) => ProgramLine {
            program_id,
            name: Some(record.name.clone()),
            sha256: Some(record.sha256),
            origin: Some(record.origin),
            carried_by: record.host.map(|host| {
                store
                    .records()
                    .iter()
                    .find(|other| other.program_id == host)
                    .map_or_else(|| host.to_string(), |other| other.name.clone())
            }),
            status: IdlPinStatus::of(record.check.as_ref()),
            context_pin: context_pin(program_id, Some(record.sha256), note),
        },
        None => ProgramLine {
            program_id,
            name: None,
            sha256: None,
            origin: None,
            carried_by: None,
            status: IdlPinStatus::NoIdl,
            context_pin: context_pin(program_id, None, note),
        },
    }
}

fn context_pin(
    program_id: Pubkey,
    local_sha: Option<[u8; 32]>,
    note: &DisplayNote,
) -> Option<ContextPinMatch> {
    let sha = note
        .pins
        .iter()
        .find(|(id, _)| *id == program_id)
        .map(|(_, sha)| *sha)?;
    Some(match local_sha {
        Some(local) if local == sha => ContextPinMatch::Same,
        Some(_) => ContextPinMatch::Differs,
        None => ContextPinMatch::Missing,
    })
}

/// An amount in a sentence, with its thousands grouped: "Transfer 1,250".
fn grouped_span(span: IntentSpan) -> IntentSpan {
    match span {
        IntentSpan::Value(mut value) if matches!(value.body, IntentBody::Amount { .. }) => {
            value.primary = group_thousands(&value.primary);
            IntentSpan::Value(value)
        }
        other => other,
    }
}

/// A decoded value that is a number, with its thousands grouped: "200,000
/// CUs". An address made only of digits, such as the System Program's, is
/// left as it is.
fn grouped_field(value: &str) -> String {
    if value.parse::<Pubkey>().is_ok() {
        return value.to_string();
    }
    group_thousands(value)
}

fn explain_one(
    store: &dyn IdlCatalog,
    clients: &mut Clients,
    instruction: &Instruction,
    note: &DisplayNote,
) -> Option<IdlExplanation> {
    let program_id = instruction.program_id;
    let slot = clients.entry(program_id).or_insert_with(|| {
        let (sha256, origin) = store
            .records()
            .iter()
            .find(|record| record.program_id == program_id)
            .map(|record| (record.sha256, record.origin))?;
        let client = store.program_client(&program_id)?;
        Some((client, sha256, origin))
    });
    let (client, sha256, origin) = slot.as_ref()?;
    // The Associated Token program reads empty data as Create, which is
    // how its first clients sent it and many still do; the IDL gives Create
    // its one-byte tag, 0.
    let tagged;
    let instruction =
        if program_id == crate::ids::ASSOCIATED_TOKEN_PROGRAM_ID && instruction.data.is_empty() {
            tagged = Instruction {
                data: vec![0],
                ..instruction.clone()
            };
            &tagged
        } else {
            instruction
        };
    let parsed = client.parse_instruction(instruction).ok().flatten()?;
    let empty = HashMap::new();
    let supplied = if note_supplies_accounts(&program_id, Some(*sha256), note) {
        &note.accounts
    } else {
        &empty
    };
    let display = get_instruction_display(client.root(), &parsed, supplied, &HashMap::new())?;
    let mut accounts = Vec::with_capacity(parsed.accounts.len() + parsed.remaining_accounts.len());
    for account in &parsed.accounts {
        accounts.push(IdlAccountLine {
            name: account.name.clone(),
            pubkey: account.meta.pubkey,
            signer: account.meta.is_signer,
            writable: account.meta.is_writable,
            hidden: display.hidden_accounts.contains(&account.name),
        });
    }
    for meta in &parsed.remaining_accounts {
        accounts.push(IdlAccountLine {
            name: "remaining".into(),
            pubkey: meta.pubkey,
            signer: meta.is_signer,
            writable: meta.is_writable,
            hidden: display.hidden_remaining.contains(&meta.pubkey),
        });
    }
    let allows_more = match parsed.path.last() {
        Some(Node::Instruction(node)) => !node.remaining_accounts.is_empty(),
        _ => false,
    };
    let unnamed_accounts = if allows_more {
        0
    } else {
        parsed.remaining_accounts.len()
    };
    let spans: Option<Vec<IntentSpan>> = display
        .spans
        .map(|spans| spans.into_iter().map(grouped_span).collect());
    // The sentence is its spans joined, so it reads as they do.
    let interpolated_intent = spans.as_ref().map(|spans| {
        spans
            .iter()
            .map(|span| match span {
                IntentSpan::Text(text) => text.as_str(),
                IntentSpan::Value(value) => value.primary.as_str(),
            })
            .collect::<String>()
    });
    let undescribed_bytes = instruction
        .data
        .len()
        .checked_sub(parsed.unread)
        .map(|read| instruction.data[read..].to_vec())
        .unwrap_or_default();
    let mut explanation = IdlExplanation {
        unnamed_accounts,
        undescribed_bytes,
        idl_sha256: *sha256,
        origin: *origin,
        intent: display.intent,
        interpolated_intent,
        spans,
        fields: display.fields.into_iter().map(idl_field).collect(),
        hidden_fields: display.hidden.into_iter().map(idl_field).collect(),
        accounts_needed: required_accounts_for_display(client.root(), &parsed),
        accounts,
    };
    if is_never_expiring_advance(instruction) {
        say_never_expires(&mut explanation);
    }
    Some(explanation)
}

/// A field as a screen lists it. A byte string longer than `LONG_BYTES`, as
/// its IDL type says (`bytes`, or an array of `u8`), is marked: whatever the
/// IDL forgot to hide, a signature or a key thousands of digits long does
/// not fill the list. A byte string of any length keeps its bytes.
fn idl_field(field: codama_dynamic_client::DisplayField) -> IdlField {
    match field.bytes.filter(|bytes| *bytes > LONG_BYTES) {
        Some(bytes) => IdlField {
            bytes: Some(bytes),
            value: field.value,
            label: field.label,
            raw: field.raw,
        },
        None => IdlField {
            // Digits are grouped in a number, never in a byte string.
            value: match field.raw {
                Some(_) => field.value,
                None => grouped_field(&field.value),
            },
            label: field.label,
            bytes: None,
            raw: field.raw,
        },
    }
}

/// The Vector `Initialize`s of an account in a transaction are steps of
/// one creation, and each says which, after its IDL's words, so they do not
/// read as several accounts, and no step reads as the creation's last when
/// it is not. Only what the instructions carry is used, so a transaction
/// pasted or scanned with no plan in hand reads the same:
///
/// - A transaction whose first `Initialize` of the account carries the key
///   starts the creation, so its calls are its first: "step 2 of 12" for a
///   MAYO-2 account, "step 3 of 3" for an ML-DSA-44 one, as the verifier
///   the call names says how many create one. A scheme created by one call
///   says nothing.
/// - One that carries no key goes on with a creation begun before, from a
///   length the instructions do not say: its calls are counted within this
///   transaction ("call 2 of 3 in this transaction"), and a lone one "goes on
///   with its creation". No total of the creation is claimed.
/// - One with more calls for the account than create one, which no plan
///   makes, is counted within the transaction too: no step past the last.
fn number_initialize_steps(instructions: &mut [ExplainedIx]) {
    let initialize_of = |ix: &ExplainedIx| {
        (ix.program_id == PROGRAM_ID && ix.data.first() == Some(&INITIALIZE_DISCRIMINATOR))
            .then(|| {
                let account = ix.accounts.get(1).copied()?;
                let scheme = ix
                    .accounts
                    .get(3)
                    .and_then(crate::wallets::vector::SchemeId::from_verifier);
                // The discriminator and the state's length (u16), then the
                // key, which only the first `Initialize` carries.
                Some((account, scheme, ix.data.len() > 3))
            })
            .flatten()
    };
    let calls: Vec<_> = instructions.iter().map(initialize_of).collect();
    for (at, ix) in instructions.iter_mut().enumerate() {
        let Some((account, scheme, _)) = calls[at] else {
            continue;
        };
        let mine: Vec<usize> = calls
            .iter()
            .enumerate()
            .filter(|(_, call)| call.is_some_and(|(of, _, _)| of == account))
            .map(|(index, _)| index)
            .collect();
        let count = mine.len();
        let place = mine.iter().position(|index| *index == at).unwrap_or(0) + 1;
        let starts = calls[mine[0]].is_some_and(|(_, _, key)| key);
        let whole = scheme.map(crate::wallets::vector::SchemeId::initialize_count);
        // A transaction with more calls than create one (made by hand) is
        // not numbered against the creation: no step past its last.
        let words = match (starts, whole) {
            (true, Some(whole)) if whole > 1 && count <= whole => {
                format!(" (step {place} of {whole})")
            }
            (_, _) if count > 1 => format!(" (call {place} of {count} in this transaction)"),
            (false, _) => " (goes on with its creation)".to_string(),
            (true, _) => continue,
        };
        let Some(idl) = ix.idl.as_mut() else {
            continue;
        };
        idl.intent.push_str(&words);
        if let Some(sentence) = idl.interpolated_intent.as_mut() {
            sentence.push_str(&words);
        }
        if let Some(spans) = idl.spans.as_mut() {
            spans.push(IntentSpan::Text(words));
        }
    }
}

/// A Vector `Advance` whose `valid_until` is [`NEVER_EXPIRES`]: the one an
/// XMSS account signs.
fn is_never_expiring_advance(instruction: &Instruction) -> bool {
    instruction.program_id == PROGRAM_ID
        && advance_valid_until(&instruction.data) == Some(NEVER_EXPIRES)
}

/// What the IDL says of an `Advance` that never expires, said as that: its
/// sentence and its field name `u64::MAX` as a slot, which no slot reaches.
/// The sentence loses "until slot …" and says the authorization never
/// expires; the field reads "Never expires".
fn say_never_expires(explanation: &mut IdlExplanation) {
    const NEVER: &str = "Never expires";
    let slot = group_thousands(&NEVER_EXPIRES.to_string());
    for field in &mut explanation.fields {
        if field.value == slot || field.value == NEVER_EXPIRES.to_string() {
            field.value = NEVER.into();
        }
    }
    let Some(spans) = explanation.spans.as_mut() else {
        return;
    };
    let Some(at) = spans.iter().position(|span| {
        matches!(span, IntentSpan::Value(value) if value.placeholder.ends_with("validUntil"))
    }) else {
        return;
    };
    spans.remove(at);
    let before = at
        .checked_sub(1)
        .and_then(|before| match spans.get_mut(before) {
            Some(IntentSpan::Text(text)) => Some(text),
            _ => None,
        });
    match before {
        Some(text) if text.trim_end().ends_with("until slot") => {
            let kept = text.trim_end().trim_end_matches("until slot").trim_end();
            // "…, valid until slot": the "valid" goes with the slot.
            let kept = kept.strip_suffix("valid").map_or(kept, |kept| {
                kept.trim_end().trim_end_matches(',').trim_end()
            });
            *text = format!("{kept}, and the authorization never expires");
        }
        _ => spans.insert(
            at,
            IntentSpan::Text(" (the authorization never expires)".into()),
        ),
    }
    explanation.interpolated_intent = Some(
        spans
            .iter()
            .map(|span| match span {
                IntentSpan::Text(text) => text.as_str(),
                IntentSpan::Value(value) => value.primary.as_str(),
            })
            .collect(),
    );
}

//! A transaction on screen. Summary says what it does in sentences. Inspect
//! adds what it is made of: limits, accounts, programs and each field, as
//! its IDL shows them or, with Detailed, everything, down to the raw bytes. Instructions carried inside other instructions are opened
//! in both. A change a Squads instruction stores for the multisig lists its
//! actions in Summary, in the words the Proposals modal uses.

use crate::actions::programs::check_many;
use crate::state::forms::SimState;
use crate::state::session::Session;
use crate::ui::{
    format_sol, short_checksum, Address, AddressRow, BalanceDeltas, CopyButton, NamedTogether,
};
use dioxus::prelude::*;
use solana_pubkey::Pubkey;
use std::collections::{HashMap, HashSet};
use wallet_core::refill::{refill_lamports, PaidFee};
use wallet_core::{
    display_note, explain_with_note, group_thousands, ContextPinMatch, DecodedTx, ExplainedIx,
    ExplainedTx, IdlExplanation, IdlField, IdlOrigin, IdlPinStatus, InnerKind, InnerMessage,
    IntentBody, IntentSpan, IntentValue, NextKey, ScaleSource, COMPUTE_BUDGET_PROGRAM_ID,
};

mod bytes;
mod facts;
mod instruction;
mod reading;

pub use bytes::*;
pub use facts::*;
pub use instruction::*;
pub use reading::*;

/// What a transaction does that hands over control of something, however well
/// it reads. What an instruction's own sentence already says gets no strip
/// (`wallet_core::risks_told`).
#[component]
pub fn RiskNotice(explained: ExplainedTx) -> Element {
    let risks = wallet_core::risks_told(&explained);
    rsx! {
        for risk in risks {
            p { key: "{risk}", class: "warn", role: "alert", "{risk}" }
        }
    }
}

/// Gives every address drawn in `children` the change a simulation found for
/// it: `from`, or else the Sign screen's. A failed simulation changes nothing.
#[component]
pub fn SimulatedDeltas(
    #[props(default)] from: Option<Signal<SimState>>,
    children: Element,
) -> Element {
    let session = use_context::<Session>();
    let source = from.unwrap_or(session.forms.sign.simulation);
    let deltas = use_memo(move || match source() {
        SimState::Done(simulation) if simulation.error.is_none() => simulation
            .balance_changes
            .iter()
            .filter(|change| change.before != change.after)
            .map(|change| (change.pubkey, (change.before, change.after)))
            .collect(),
        _ => HashMap::new(),
    });
    use_context_provider(|| BalanceDeltas(deltas));
    rsx! { {children} }
}

/// `reading` is [`use_explained`] of `tx`. `signers` are the addresses the
/// screen lists under its signatures, inside the same [`SimulatedDeltas`]. Their
/// changes are drawn there, so Summary does not repeat them. `children` sit
/// beside the heading. With `on_inspect`, Summary says which instructions it
/// leaves out, with a button that calls it to show them. `fee_line`: the
/// screen draws [`FeeLine`] under this, so a fee payer whose only change is
/// that fee is not listed again under "Also changes". `name_by_contents`: the
/// section is headed "Instructions" in Summary too, for a page already
/// titled "Transaction", so a heading never repeats its page's title.
#[component]
pub fn TxView(
    tx: DecodedTx,
    reading: TxReading,
    inspect: bool,
    #[props(default)] signers: Vec<Pubkey>,
    #[props(default)] on_inspect: Option<EventHandler<()>>,
    #[props(default)] fee_line: bool,
    #[props(default)] name_by_contents: bool,
    children: Element,
) -> Element {
    let shown = tx.clone();
    let TxReading {
        explained,
        waiting,
        gave_up,
        ..
    } = reading;
    // Summary names only some accounts, in sentences that say what moves, so
    // a named account carries no balance change. One that changes and is
    // neither named nor a signer gets a line of its own, with its change;
    // Inspect lists every account.
    let deltas = try_use_context::<BalanceDeltas>();
    let unnamed: Vec<Pubkey> = match deltas {
        Some(deltas) if !inspect => {
            let mut named: HashSet<Pubkey> = signers.into_iter().collect();
            summary_addresses(&explained.instructions, &mut named);
            let deltas = deltas.0.read();
            // The fee line states what the fee payer pays in fees.
            let fee_payer = shown.fee_payer().filter(|_| fee_line);
            let fee = shown.fee_lamports();
            let only_the_fee = |pubkey: &Pubkey| {
                Some(*pubkey) == fee_payer
                    && deltas
                        .get(pubkey)
                        .is_some_and(|(before, after)| after < before && before - after <= fee)
            };
            shown
                .accounts
                .iter()
                .map(|account| account.pubkey)
                .filter(|pubkey| {
                    deltas.contains_key(pubkey) && !named.contains(pubkey) && !only_the_fee(pubkey)
                })
                .collect()
        }
        _ => Vec::new(),
    };
    let last = unnamed.len().saturating_sub(1);
    // A Vector account and the address it signs as are one wallet: each is
    // shown by the name of the other when only one of them has a name.
    let instructions = explained.instructions.clone();
    let pairs = use_memo(use_reactive!(|(instructions)| {
        let mut pairs = HashMap::new();
        vector_pairs(&instructions, &mut pairs);
        pairs
    }));
    use_context_provider(|| NamedTogether(pairs));
    // What InstructionList leaves out of Summary at the top level.
    let left_out = match on_inspect {
        Some(on_inspect) if !inspect && !waiting => {
            // Their places in the message, which the cards shown keep.
            let places: Vec<String> = explained
                .instructions
                .iter()
                .enumerate()
                .filter(|(_, ix)| ix.program_id == COMPUTE_BUDGET_PROGRAM_ID)
                .map(|(i, _)| (i + 1).to_string())
                .collect();
            (!places.is_empty()).then_some((places, on_inspect))
        }
        _ => None,
    };

    rsx! {
        if inspect {
            TxFacts { tx: shown.clone() }
        }
        div { class: "sign-status",
            h3 { if inspect || name_by_contents { "Instructions" } else { "Transaction" } }
            if inspect {
                InspectDetail {}
            }
            {children}
        }
        RiskNotice { explained: explained.clone() }
        if worded_from_chain(&explained.instructions) {
            p { class: "warn", role: "note",
                "Instructions marked \"IDL from the chain\" are explained by an IDL that whoever controls the program wrote. Review the transaction before signing it."
            }
        }
        ReadingNote { waiting, gave_up }
        // Above the cards, so the numbers they start at explain themselves.
        if let Some((places, on_inspect)) = left_out {
            p { class: "ix-left-out muted",
                match places.as_slice() {
                    [one] => rsx! { "Instruction {one} sets the compute budget and is not shown." },
                    [rest @ .., last] => rsx! {
                        "Instructions {rest.join(\", \")} and {last} set the compute budget and are not shown."
                    },
                    [] => rsx! {},
                }
                button { class: "link-btn",
                    r#type: "button",
                    onclick: move |_| on_inspect.call(()),
                    "Inspect"
                }
            }
        }
        if !waiting {
            InstructionList { instructions: explained.instructions.clone(), inspect, paid: PaidFee::of(&shown) }
        }
        if !unnamed.is_empty() {
            p { class: "fee-line muted",
                "Also changes "
                for (i, pubkey) in unnamed.into_iter().enumerate() {
                    // The comma closes its own item: the line's gap follows it.
                    span { key: "{pubkey}",
                        Address { pubkey, delta: true }
                        if i < last {
                            ","
                        }
                    }
                }
            }
        }
        if inspect {
            AccountList { tx: shown.clone() }
            ProgramList { explained_programs: explained.programs.clone() }
        }
    }
}

/// The Vector accounts the `Passthrough`s of `instructions` run as, each
/// with the system address it signs as, and that address with its account.
fn vector_pairs(instructions: &[ExplainedIx], pairs: &mut HashMap<Pubkey, (Pubkey, &'static str)>) {
    for inner in instructions.iter().filter_map(|ix| ix.inner.as_ref()) {
        if let InnerKind::Passthrough { signers } = &inner.kind {
            for signer in signers {
                if let Some(system) = signer.system {
                    pairs.insert(signer.account, (system, "Vector account"));
                    pairs.insert(system, (signer.account, "signing address"));
                }
            }
        }
        vector_pairs(&inner.instructions, pairs);
    }
}

/// Every address Summary draws for `instructions`, the way
/// [`InstructionBody`] decides what to draw.
fn summary_addresses(instructions: &[ExplainedIx], named: &mut HashSet<Pubkey>) {
    for ix in instructions {
        let envelope = matches!(
            ix.inner.as_ref().map(|inner| &inner.kind),
            Some(
                InnerKind::Authorization { .. }
                    | InnerKind::Passthrough { .. }
                    | InnerKind::TokenBatch
                    | InnerKind::SquadsCheck { .. }
            )
        );
        if !envelope {
            match &ix.idl {
                Some(IdlExplanation {
                    spans: Some(spans), ..
                }) => named.extend(spans.iter().filter_map(|span| match span {
                    IntentSpan::Value(IntentValue {
                        body: IntentBody::Address(pubkey),
                        ..
                    }) => Some(*pubkey),
                    _ => None,
                })),
                Some(idl) => named.extend(idl.accounts.iter().map(|account| account.pubkey)),
                None => named.extend(ix.accounts.iter().copied()),
            }
        }
        if let Some(inner) = &ix.inner {
            match &inner.kind {
                // Summary leaves the nonce to Inspect.
                InnerKind::Authorization { authorities, .. } => {
                    for key in authorities {
                        named.insert(key.authority);
                        named.insert(key.address);
                    }
                }
                InnerKind::SquadsTransaction { vault, .. } => {
                    named.insert(*vault);
                }
                InnerKind::SquadsSync { vault, signers, .. } => {
                    named.insert(*vault);
                    named.extend(signers.iter().copied());
                }
                InnerKind::ProposalTransaction {
                    governance,
                    proposal,
                    ..
                } => {
                    named.insert(*governance);
                    named.insert(*proposal);
                }
                InnerKind::Passthrough { signers } => {
                    for signer in signers {
                        named.insert(signer.account);
                        named.extend(signer.system);
                    }
                }
                InnerKind::TokenBatch => {}
                InnerKind::SquadsCheck {
                    multisig, vault, ..
                } => {
                    named.insert(*multisig);
                    named.insert(*vault);
                }
            }
            summary_addresses(&inner.instructions, named);
        }
    }
}

/// Instructions in order, each numbered within its own level. Summary leaves
/// out ComputeBudget instructions: what they cost is the fee line, and
/// Inspect states the limits. The rest keep their numbers, the ones a failed
/// simulation names. `paid`: the fee of the transaction they are in, so a
/// transfer that pays it back to the fee payer is named a refill (D29).
#[component]
pub fn InstructionList(
    instructions: Vec<ExplainedIx>,
    inspect: bool,
    #[props(default)] paid: Option<PaidFee>,
) -> Element {
    rsx! {
        ol { class: "ix-list",
            for (i, ix) in instructions
                .into_iter()
                .enumerate()
                .filter(|(_, ix)| inspect || ix.program_id != COMPUTE_BUDGET_PROGRAM_ID)
            {
                li { class: "ix-card", key: "{i}",
                    span { class: "ix-num", "aria-hidden": "true", "{i + 1}" }
                    div { class: "ix-body",
                        if let Some(lamports) = paid.and_then(|paid| refill_lamports(&paid, &ix.program_id, &ix.accounts, &ix.data)) {
                            FeeRefillLine { lamports }
                        }
                        InstructionBody { ix, inspect, paid }
                    }
                }
            }
        }
    }
}

#[component]
fn InstructionBody(ix: ExplainedIx, inspect: bool, paid: Option<PaidFee>) -> Element {
    // A programmatic signer's Execute only carries other instructions. In
    // Summary it is a heading for what it carries. So are a token batch and
    // a Squads check, whose heading says all its own row would.
    let envelope = matches!(
        ix.inner.as_ref().map(|inner| &inner.kind),
        Some(
            InnerKind::Authorization { .. }
                | InnerKind::Passthrough { .. }
                | InnerKind::TokenBatch
                | InnerKind::SquadsCheck { .. }
        )
    );
    let inner = ix.inner.clone();
    // Without an IDL the row says already that nothing reads it.
    let unopened = ix.idl.is_some() && wallet_core::carries_unopened(&ix);
    // A change to a Squads multisig stored here: its actions, in the words
    // the Proposals modal uses. Inspect shows its fields.
    let change = (!inspect)
        .then(|| wallet_core::squads::stored_change_actions(&ix.program_id, &ix.data))
        .flatten();
    // A Vector Passthrough, a programmatic signer's Execute and a token batch
    // say what they are as any instruction does, by their IDL's intent, before
    // who they run as and what they carry.
    let envelope_title = match (&ix.idl, ix.inner.as_ref().map(|inner| &inner.kind)) {
        (
            Some(idl),
            Some(
                InnerKind::Passthrough { .. }
                | InnerKind::Authorization { .. }
                | InnerKind::TokenBatch,
            ),
        ) if !inspect => Some(idl.intent.clone()),
        _ => None,
    };
    rsx! {
        if let Some(intent) = envelope_title {
            p { class: "ix-title", "{intent}" }
        }
        if inspect || !envelope {
            if let Some(idl) = ix.idl.clone() {
                IdlInstruction { idl, data: ix.data.clone(), inspect }
            } else {
                UnknownInstruction { ix: ix.clone(), inspect }
            }
        }
        if unopened {
            p { class: "warn", "This app can't show what this would run." }
        }
        if let Some(actions) = change {
            ol { class: "change-actions",
                for (at, said) in wallet_core::squads::change_lines(None, &actions).into_iter().enumerate() {
                    li { key: "{at}", class: "change-card",
                        if actions.len() > 1 {
                            span { class: "change-number", "{at + 1}" }
                        }
                        crate::ui::SaidLine { said }
                    }
                }
            }
        }
        if let Some(inner) = inner {
            InnerBlock { inner, inspect, paid }
        }
    }
}

/// Above a transfer that pays the fee payer back the fee of its
/// transaction: what it is, and that the app adds it for a fee payer whose
/// refill is on (D29).
#[component]
fn FeeRefillLine(lamports: u64) -> Element {
    rsx! {
        p { class: "chip-row ix-refill",
            span { class: "chip kind", "Fee refill" }
            span { class: "muted",
                "Pays back the fee ({format_sol(lamports)})."
            }
        }
    }
}

#[component]
fn InnerBlock(inner: InnerMessage, inspect: bool, paid: Option<PaidFee>) -> Element {
    rsx! {
        div { class: "inner-block",
            match inner.kind.clone() {
                InnerKind::Authorization {
                    authorities,
                    forwarded,
                    nonce_account,
                    nonce_authority,
                    nonce_value,
                } => rsx! {
                    for key in authorities {
                        div { class: "chip-row inner-head", key: "{key.authority}",
                            span { "Authorized by" }
                            Address { pubkey: key.authority }
                            span { "acting as" }
                            Address { pubkey: key.address }
                            if key.signed {
                                span { class: "chip ok", "signed" }
                            } else {
                                span { class: "chip warn", "not signed" }
                            }
                        }
                    }
                    if inspect && !forwarded.is_empty() {
                        div { class: "chip-row",
                            span { class: "muted", "also signing the transaction" }
                            for pubkey in forwarded {
                                Address { key: "{pubkey}", pubkey }
                            }
                        }
                    }
                    // Summary says who authorized and what runs. The nonce
                    // that lets it run once is Inspect's.
                    if inspect {
                        div { class: "chip-row",
                            span { "Runs once, when nonce" }
                            Address { pubkey: nonce_account }
                            span { "is next in line" }
                        }
                        div { class: "chip-row",
                            span { class: "muted", "nonce authority" }
                            Address { pubkey: nonce_authority }
                        }
                        p { class: "muted",
                            "signed against nonce value "
                            code { class: "mono", "{nonce_value}" }
                        }
                    }
                },
                InnerKind::SquadsTransaction { vault, vault_index } => rsx! {
                    div { class: "chip-row inner-head",
                        span { "Stored for vault" }
                        Address { pubkey: vault }
                        if inspect {
                            span { class: "muted", "(number {vault_index})" }
                        }
                        span { "to run after approval" }
                    }
                },
                InnerKind::SquadsSync { vault, vault_index, signers } => rsx! {
                    div { class: "chip-row inner-head",
                        span { "Runs now as vault" }
                        Address { pubkey: vault }
                        if inspect {
                            span { class: "muted", "(number {vault_index})" }
                        }
                        span { "approved by the members who sign:" }
                    }
                    div { class: "chip-row",
                        for signer in signers {
                            Address { pubkey: signer }
                        }
                    }
                },
                InnerKind::ProposalTransaction {
                    governance,
                    proposal,
                    option_index,
                    transaction_index,
                } => rsx! {
                    div { class: "chip-row inner-head",
                        span { "Added to proposal" }
                        Address { pubkey: proposal }
                        if inspect {
                            span { class: "muted",
                                "(option {option_index}, transaction {transaction_index})"
                            }
                        }
                        span { "for governance" }
                        Address { pubkey: governance }
                        span { "to run if it passes" }
                    }
                },
                InnerKind::Passthrough { signers } => rsx! {
                    for signer in signers {
                        div { class: "chip-row inner-head", key: "{signer.account}",
                            span { "Runs as" }
                            // A wallet's address is its account's system
                            // PDA; the account itself only keeps the key.
                            if let Some(system) = signer.system {
                                Address { pubkey: system }
                                if inspect {
                                    span { class: "muted", "the wallet of Vector account" }
                                    Address { pubkey: signer.account }
                                }
                            } else {
                                Address { pubkey: signer.account }
                            }
                        }
                        match signer.next_key {
                            Some(NextKey::Replaces(_)) => rsx! {
                                p { class: "warn",
                                    "This replaces the key that controls the account."
                                }
                            },
                            None => rsx! {},
                        }
                    }
                },
                // Its title says what it is, and its instructions the rest.
                InnerKind::TokenBatch => rsx! {},
                InnerKind::SquadsCheck {
                    multisig,
                    transaction_index,
                    vault,
                    vault_index,
                    member,
                    action,
                } => rsx! {
                    div { class: "chip-row inner-head",
                        span { "The vote lands only if proposal #{transaction_index} of multisig" }
                        Address { pubkey: multisig }
                        span { "holds exactly these, to run as vault" }
                        Address { pubkey: vault }
                        if inspect {
                            span { class: "muted", "(number {vault_index})" }
                        }
                    }
                    if inspect {
                        div { class: "chip-row",
                            span { class: "muted", "for" }
                            Address { pubkey: member }
                            span { class: "muted", "to {action.label()}" }
                        }
                    }
                },
            }
            InstructionList { instructions: inner.instructions.clone(), inspect, paid }
        }
    }
}

/// No stored IDL reads this instruction, so nothing is claimed about it.
#[component]
fn UnknownInstruction(ix: ExplainedIx, inspect: bool) -> Element {
    let session = use_context::<Session>();
    let known = session
        .idl_records()
        .iter()
        .any(|record| record.program_id == ix.program_id);
    // Explaining leaves a Passthrough closed, IDL and all, only when its
    // bytes are not what the program reads.
    let passthrough = ix.program_id == wallet_core::vector::PROGRAM_ID
        && ix.data.first() == Some(&wallet_core::vector::PASSTHROUGH_DISCRIMINATOR);
    let hex = hex::encode(&ix.data);
    let bytes = ix.data.len();
    let count = ix.accounts.len();
    rsx! {
        p { class: "warn",
            if passthrough {
                "This Vector Passthrough is malformed. It would fail on chain, and what it carries is not shown."
            } else if known {
                "The stored IDL for this program does not recognise this instruction."
            } else {
                "No IDL for this program."
            }
        }
        div { class: "chip-row",
            span { class: "muted", "program" }
            Address { pubkey: ix.program_id }
            if !inspect {
                span { class: "muted",
                    "{group_thousands(&count.to_string())} accounts · {group_thousands(&bytes.to_string())} bytes of data"
                }
            }
        }
        // Nothing names these accounts, so they are listed by position.
        if !ix.accounts.is_empty() {
            AccountRowDeltas { inspect,
                ul { class: "ix-accounts",
                    for (i, account) in ix.accounts.iter().copied().enumerate() {
                        li { class: "chip-row", key: "{i}",
                            span { class: "muted ix-account-name", "#{i + 1}" }
                            AddressRow { pubkey: account, full: true }
                        }
                    }
                }
            }
        }
        // No IDL names what the data holds, so it is always there to open.
        if inspect {
            DataBytes { hex }
        }
    }
}

/// Whether an IDL read from the chain puts any of `instructions` in words,
/// at any depth.
fn worded_from_chain(instructions: &[ExplainedIx]) -> bool {
    instructions.iter().any(|ix| {
        ix.idl
            .as_ref()
            .is_some_and(|idl| idl.origin.is_read_from_chain())
            || ix
                .inner
                .as_ref()
                .is_some_and(|inner| worded_from_chain(&inner.instructions))
    })
}

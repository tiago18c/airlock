//! A record of what every carrier comes to, opened and not, on its own and
//! inside others: the verdict, the risks, what the screen is given, what Build
//! makes of it, what is stored for later and what the clear signing checks
//! find. `carried_record.txt` is that record. How a carrier is told apart and
//! opened may change; a line of the record only with a decision behind it.
//!
//! On a difference the test names the lines. `RECORD_CARRIED=<file>` writes
//! what it found there.

use super::*;
use crate::edit::{open_for_edit, OpenedIx};
use crate::fixtures::{blockhash, compile, pk, shipped_catalog, transfer};
use crate::idl::catalog::IdlCatalog;
use crate::ids::{SYSTEM_PROGRAM_ID, TOKEN_PROGRAM_ID};
use crate::review::explain::{explain_transaction, ExplainedIx, InnerMessage};
use crate::review::{
    approval_shape, checked_in, plain_approval, quick_sign, risks_in, risks_told, stored_for_later,
    ApprovalShape,
};
use crate::tx::decode::decode_v1_transaction;
use crate::wallets::programmatic::{programmatic_signer_address, Authorization, SignerNonce};
use crate::wallets::squads::{
    CheckForm, ConfigAction, ProposalCheck, Squad, SyncVersion, VoteAction,
};
use crate::wallets::vector::multi_passthrough;
use sha2::{Digest, Sha256};
use solana_instruction::{AccountMeta, Instruction};
use std::collections::BTreeMap;

const PAYER: u8 = 1;
const AUTHORITY: u8 = 20;
const VECTOR_ACCOUNT: u8 = 40;

/// What the screen is given of `instruction` beside its own words: what it
/// carries, how many changes to a multisig it stores, and whether it says that
/// it carries something nothing here opens.
fn given(instruction: &ExplainedIx) -> (Option<&InnerMessage>, Option<usize>, bool) {
    match &instruction.carried {
        Carried::NotACarrier => (None, None, false),
        Carried::Opened(inner) => (Some(inner), None, false),
        Carried::StoredChange(actions) => (None, Some(actions.len()), false),
        Carried::Unreadable => (None, None, true),
    }
}

/// The first word of a kind, as `Debug` writes it.
fn kind(of: &impl std::fmt::Debug) -> String {
    let written = format!("{of:?}");
    written
        .split([' ', '{', '('])
        .next()
        .unwrap_or_default()
        .to_owned()
}

fn shown(instructions: &[ExplainedIx]) -> String {
    let one = |instruction: &ExplainedIx| {
        let words = match &instruction.idl {
            Some(idl) if idl.unnamed_accounts > 0 => format!("{}+", idl.intent),
            Some(idl) => idl.intent.clone(),
            None => "raw".into(),
        };
        let (inner, change, closed) = given(instruction);
        let inner = inner
            .map(|inner| format!(" > {}[{}]", kind(&inner.kind), shown(&inner.instructions)))
            .unwrap_or_default();
        let change = change
            .map(|count| format!(" > {count} changes"))
            .unwrap_or_default();
        format!(
            "{words}{inner}{change}{}",
            if closed { " > closed" } else { "" }
        )
    };
    instructions.iter().map(one).collect::<Vec<_>>().join(", ")
}

/// How Build opens `instructions`. Everything it can write again goes to
/// `written`: as it was, and with a payment added.
fn edited(instructions: &[OpenedIx], written: &mut String) -> String {
    let mut one = |opened: &OpenedIx| match opened {
        OpenedIx::Idl(_) => "form".to_owned(),
        OpenedIx::Raw(_) => "raw".to_owned(),
        OpenedIx::Carried { carrier, inner } => {
            let more = [transfer(pk(6), pk(7), 8)];
            *written += &format!("{:?}{:?}", carrier.kind, carrier.wrap(&more));
            let inside = edited(inner, written);
            format!("{}[{inside}]", kind(&carrier.kind))
        }
    };
    instructions
        .iter()
        .map(&mut one)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Every kind this instruction, and what it carries, opens as, in full.
fn kinds(instructions: &[ExplainedIx], out: &mut String) {
    for instruction in instructions {
        if let Some(inner) = given(instruction).0 {
            *out += &format!("{:?}", inner.kind);
            kinds(&inner.instructions, out);
        }
    }
}

/// One line for a transaction of `instructions`. What is too long to read is
/// the digest at its end.
fn line(catalogs: [&dyn IdlCatalog; 2], instructions: Vec<Instruction>) -> String {
    let tx = decode_v1_transaction(&compile(pk(PAYER), instructions).wire).unwrap();
    let mut whole = String::new();
    let mut told = Vec::new();
    // Without any IDL, only the words may differ.
    for catalog in catalogs {
        let explained = explain_transaction(catalog, &tx);
        let verdict = quick_sign(&tx, &[pk(PAYER)], &explained);
        let checked = checked_in(&explained);
        let shape = approval_shape(&explained);
        let open = matches!(shape, ApprovalShape::Open(_));
        // Asked for only once the shape is open, as Review and Sign does.
        let plain = open.then(|| plain_approval(&tx));
        kinds(&explained.instructions, &mut whole);
        let programs: Vec<_> = explained
            .programs
            .iter()
            .map(|one| one.program_id)
            .collect();
        whole += &format!(
            "{:?}{:?}{checked:?}{shape:?}{plain:?}{programs:?}",
            risks_in(&explained),
            risks_told(&explained)
        );
        told.push(format!(
            "unread {} risky {} | {} | checks {} {}",
            verdict.unread,
            verdict.risky,
            shown(&explained.instructions),
            checked.len(),
            kind(&shape),
        ));
    }
    let opened = open_for_edit(catalogs[0], &tx);
    let edit = edited(&opened.instructions, &mut whole);
    let later = stored_for_later(&tx);
    whole += &format!("{later:?}{}", told[1]);
    let digest = hex::encode(&Sha256::digest(whole)[..6]);
    format!(
        "{} | edit {edit} | later {} | {digest}",
        told[0],
        later.len()
    )
}

/// `instructions` in an `Execute` by one authority.
fn execute(instructions: &[Instruction]) -> Instruction {
    let authority = pk(AUTHORITY);
    let nonce = SignerNonce {
        account: pk(22),
        authority: programmatic_signer_address(&authority),
        value: blockhash(3),
    };
    Authorization::new(instructions, &[authority], nonce)
        .unwrap()
        .submit_instruction_unsigned(&BTreeMap::new())
        .unwrap()
}

/// `instructions` in a `Passthrough` as one Vector wallet.
fn pass(instructions: &[Instruction]) -> Instruction {
    multi_passthrough(&[pk(VECTOR_ACCOUNT)], instructions).unwrap()
}

/// `instruction` with its data cut short by one byte.
fn cut(mut instruction: Instruction) -> Instruction {
    instruction.data.pop();
    instruction
}

fn check(form: CheckForm, member: Pubkey) -> Instruction {
    let squad = Squad::v4(&pk(50));
    ProposalCheck {
        form,
        squad,
        transaction_index: 4,
        vault_index: 0,
        vault: squad.vault(0),
        ephemeral_signers: 0,
        member,
        action: VoteAction::Approve,
        instructions: vec![transfer(squad.vault(0), pk(2), 5)],
    }
    .instruction(&[])
}

/// Every carrier in its opened form, and in forms that do not open.
fn carriers() -> Vec<(String, Instruction)> {
    let me = pk(PAYER);
    let payment = [transfer(pk(3), pk(2), 5)];
    let mut all: Vec<(String, Instruction)> = vec![
        ("execute".into(), execute(&payment)),
        ("execute, cut".into(), cut(execute(&payment))),
        ("passthrough".into(), pass(&payment)),
        ("passthrough, cut".into(), cut(pass(&payment))),
    ];
    for (name, squad) in [
        ("v4", Squad::v4(&pk(50))),
        ("smart", Squad::smart_account(7)),
    ] {
        let sent = [transfer(squad.vault(0), pk(2), 5)];
        let tables = [(pk(90), vec![pk(2)])];
        let actions = [
            ConfigAction::ChangeThreshold(2),
            ConfigAction::SetTimeLock(9),
        ];
        let stored = squad.create_transaction(4, 0, &sent, &me, &me).unwrap();
        let change = squad.create_change(4, &actions, &me, &me).unwrap();
        let from_table = squad.create_transaction_with_tables(4, 0, &sent, &tables, 0, &me, &me);
        all.extend([
            (format!("{name} stored"), stored.clone()),
            (format!("{name} stored, cut"), cut(stored)),
            (format!("{name} stored, from a table"), from_table.unwrap()),
            (format!("{name} change"), change.clone()),
            (format!("{name} change, cut"), cut(change)),
        ]);
        for version in [SyncVersion::V1, SyncVersion::V2] {
            if let Some(sync) = squad.execute_sync_as(version, 0, &sent, &[me]) {
                all.push((format!("{name} sync {version:?}"), sync.clone()));
                all.push((format!("{name} sync {version:?}, cut"), cut(sync)));
            }
        }
    }
    for form in [CheckForm::TopLevel, CheckForm::Cpi] {
        all.push((format!("check {form:?}"), check(form, me)));
        all.push((format!("check {form:?}, cut"), cut(check(form, me))));
    }
    // Option 0, transaction 1, no hold-up, one instruction with two accounts.
    let mut data = vec![9, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0];
    data.extend(SYSTEM_PROGRAM_ID.to_bytes());
    data.extend(2u32.to_le_bytes());
    for meta in &payment[0].accounts {
        data.extend(meta.pubkey.to_bytes());
        data.extend([u8::from(meta.is_signer), u8::from(meta.is_writable)]);
    }
    data.extend((payment[0].data.len() as u32).to_le_bytes());
    data.extend(&payment[0].data);
    let insert = Instruction {
        program_id: REALMS_GOVERNANCE_PROGRAM_ID,
        accounts: (60..68)
            .map(|n| AccountMeta::new_readonly(pk(n), false))
            .collect(),
        data,
    };
    all.push(("realms insert".into(), insert.clone()));
    all.push(("realms insert, cut".into(), cut(insert)));
    // The owner of a token account set to key 66, and one account to spare.
    let hand_over = [&[255u8, 2, 35, 6, 2, 1][..], &[66; 32]].concat();
    for (name, program_id) in [
        ("token", TOKEN_PROGRAM_ID),
        ("token-2022", TOKEN_2022_PROGRAM_ID),
    ] {
        let batch = Instruction {
            program_id,
            accounts: vec![
                AccountMeta::new(pk(3), false),
                AccountMeta::new_readonly(me, true),
                AccountMeta::new_readonly(pk(9), false),
            ],
            data: hand_over.clone(),
        };
        all.push((format!("{name} batch"), batch.clone()));
        all.push((format!("{name} batch, cut"), cut(batch)));
    }
    all
}

/// The transactions of the record, each with its name.
fn cases() -> Vec<(String, Vec<Instruction>)> {
    let mut all = Vec::new();
    let mut add = |name: &str, instructions| all.push((name.to_owned(), instructions));

    let vault = Squad::v4(&pk(51));
    for (name, one) in carriers() {
        let one = || one.clone();
        let mut deep = one();
        for _ in 0..3 {
            deep = pass(&[deep]);
        }
        let stored = vault.create_transaction(8, 0, &[one()], &pk(PAYER), &pk(PAYER));
        for (place, instruction) in [
            ("alone", one()),
            ("in execute", execute(&[one()])),
            ("in passthrough", pass(&[one()])),
            ("in both", pass(&[execute(&[one()])])),
            ("stored", stored.unwrap()),
            ("3 deep", deep.clone()),
            ("4 deep", pass(&[deep])),
        ] {
            add(&format!("{name}, {place}"), vec![instruction]);
        }
    }
    // Everything in the list by its first bytes alone, which opens nothing.
    for (program, instructions) in CARRIERS {
        for named in *instructions {
            let bare = Instruction {
                program_id: *program,
                accounts: vec![AccountMeta::new_readonly(pk(9), false)],
                data: named.1.to_vec(),
            };
            let program = &program.to_string()[..4];
            add(
                &format!("{program} {}, bare", named.0),
                vec![execute(std::slice::from_ref(&bare)), bare],
            );
        }
    }
    // A proposal stored, opened, approved and run by one transaction.
    for (name, squad) in [
        ("v4", Squad::v4(&pk(50))),
        ("smart", Squad::smart_account(7)),
    ] {
        let me = pk(PAYER);
        let sent = [transfer(squad.vault(0), pk(2), 5)];
        let actions = [ConfigAction::ChangeThreshold(2)];
        let tables = [(pk(90), vec![pk(2)])];
        let open = || vec![squad.create_proposal(4, &me, &me), squad.approve(4, &me)];
        let run = squad.execute(4, 0, &sent, &me);
        for (what, stores) in [
            ("stored", squad.create_transaction(4, 0, &sent, &me, &me)),
            ("change", squad.create_change(4, &actions, &me, &me)),
            (
                "from a table",
                squad.create_transaction_with_tables(4, 0, &sent, &tables, 0, &me, &me),
            ),
        ] {
            let all = [vec![stores.unwrap()], open()].concat();
            let run = [all.clone(), vec![run.clone()]].concat();
            add(&format!("{name} {what} and approved"), all.clone());
            add(&format!("{name} {what} and run"), run.clone());
            add(
                &format!("{name} {what} and approved in both"),
                vec![pass(&[execute(&all)])],
            );
            add(
                &format!("{name} {what} and run in execute"),
                vec![execute(&run)],
            );
        }
    }
    // Votes a check can pin, by what they run in.
    let squad = Squad::v4(&pk(50));
    let signer = programmatic_signer_address(&pk(AUTHORITY));
    let wallet = crate::wallets::vector::system_pda(&pk(VECTOR_ACCOUNT));
    let vote = |member| squad.approve(4, &member);
    let both = |member| [check(CheckForm::Cpi, member), vote(member)];
    let me = pk(PAYER);
    let mut deep = vote(wallet);
    let mut nested = vec![("vote", vec![vote(me)])];
    nested.push(("checked", vec![check(CheckForm::TopLevel, me), vote(me)]));
    nested.push(("vote in execute", vec![execute(&[vote(signer)])]));
    nested.push(("checked in execute", vec![execute(&both(signer))]));
    nested.push(("vote in passthrough", vec![pass(&[vote(wallet)])]));
    nested.push(("checked in passthrough", vec![pass(&both(wallet))]));
    nested.push(("other's vote in execute", vec![execute(&[vote(wallet)])]));
    nested.push(("vote in both", vec![pass(&[execute(&[vote(signer)])])]));
    nested.push(("vote in cut", vec![cut(execute(&[vote(signer)]))]));
    for _ in 0..3 {
        deep = pass(&[deep]);
    }
    nested.push(("vote 3 deep", vec![deep.clone()]));
    deep = pass(&[deep]);
    nested.push(("vote 4 deep", vec![deep.clone()]));
    nested.push(("vote 5 deep", vec![pass(&[deep])]));
    for (name, instructions) in nested {
        add(name, instructions);
    }
    all
}

/// One line for each of [`cases`], read on a few threads: a debug build takes
/// its time over the smart account program's IDL.
fn record() -> String {
    // Devnet, where every program the app calls has its IDL.
    let shipped = shipped_catalog(crate::IdlNetwork::Devnet).view();
    let cases = cases();
    let threads = std::thread::available_parallelism().map_or(1, |all| all.get().min(8));
    let read = |from: usize| {
        let shipped = shipped.clone();
        let mine = cases.iter().enumerate().skip(from).step_by(threads);
        mine.map(|(at, (name, instructions))| {
            let line = line([&shipped, &crate::NoIdls], instructions.clone());
            (at, format!("{name}: {line}\n"))
        })
        .collect::<Vec<_>>()
    };
    let mut lines: Vec<(usize, String)> = std::thread::scope(|scope| {
        let read = &read;
        let running: Vec<_> = (0..threads)
            .map(|from| scope.spawn(move || read(from)))
            .collect();
        running
            .into_iter()
            .flat_map(|one| one.join().unwrap())
            .collect()
    });
    lines.sort();
    lines.into_iter().map(|(_, line)| line).collect()
}

#[test]
fn what_every_carrier_comes_to_is_as_recorded() {
    let found = record();
    if let Ok(path) = std::env::var("RECORD_CARRIED") {
        std::fs::write(path, &found).unwrap();
    }
    let recorded = include_str!("carried_record.txt").replace("\r\n", "\n");
    let wrong: Vec<String> = (recorded.lines().zip(found.lines()))
        .filter(|(recorded, found)| recorded != found)
        .map(|(recorded, found)| format!("- {recorded}\n+ {found}"))
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert_eq!(recorded.lines().count(), found.lines().count());
}

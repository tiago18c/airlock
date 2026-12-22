//! Whether a transaction can be signed from a short prompt, without the full
//! Sign screen.
//!
//! Three things have to hold. Every instruction was put in words, so the
//! prompt shows all of what is being signed. Those words came from an IDL the
//! user can stand behind: one that ships with the app or one they imported.
//! And this device can add every signature that is missing, so signing
//! finishes the job. Anything else needs the Sign screen, where raw
//! instructions can be inspected and signatures collected from other devices.
//!
//! A prompt may still offer to sign what finishes the job without the first
//! two, as long as it says the summary cannot be trusted.

use crate::idl::catalog::IdlOrigin;
use crate::review::carriers::Carried;
use crate::review::explain::{ExplainedIx, ExplainedTx};
use crate::review::risk::risks_in;
use crate::review::signing::{signing_status_in, LocalKeys};
use crate::tx::decode::DecodedTx;
use crate::wallets::relay::AuthContext;
use solana_pubkey::Pubkey;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuickSign {
    /// Instructions, at any depth, that no stored IDL put in words, or that
    /// carry others this app could not open, whatever the words.
    pub unread: usize,
    /// Instructions, at any depth, put in words by an IDL read from the
    /// chain. Whoever controls the program wrote it.
    pub unvetted: usize,
    /// Signatures only another device can add.
    pub elsewhere: usize,
    /// Signatures this device can add now.
    pub signable: usize,
    /// Things it does that hand over control, however well it reads. See
    /// [`crate::review::risk`].
    pub risky: usize,
}

impl QuickSign {
    /// Every instruction can be shown as what it does.
    pub fn cleartext(&self) -> bool {
        self.unread == 0
    }

    /// Signing here leaves nothing missing.
    pub fn completes(&self) -> bool {
        self.elsewhere == 0 && self.signable > 0
    }

    /// No instruction was worded by an IDL the program's own authority wrote.
    pub fn vetted(&self) -> bool {
        self.unvetted == 0
    }

    pub fn allowed(&self) -> bool {
        self.cleartext() && self.vetted() && self.completes()
    }

    /// [`Self::allowed`], when `left` of the missing signatures are for
    /// whoever sent the transaction to add once it has it back.
    pub fn allowed_leaving(&self, left: usize) -> bool {
        self.cleartext() && self.vetted() && self.completes_leaving(left)
    }

    /// Signing here leaves nothing missing but the `left` signatures of
    /// whoever sent the transaction, whatever its summary reads.
    pub fn completes_leaving(&self, left: usize) -> bool {
        self.signable > 0 && self.elsewhere == left
    }
}

/// Judge `tx` for a device holding the keys `local`. `explained` is `tx` as
/// read with the IDLs on this device.
///
/// An IDL read from the chain still explains its program, on this prompt and
/// on the Sign screen. It does not count toward signing from the prompt: a
/// site with a program of its own could publish one that words a draining
/// instruction harmlessly.
pub fn quick_sign(tx: &DecodedTx, local: &[Pubkey], explained: &ExplainedTx) -> QuickSign {
    quick_sign_in(
        tx,
        &LocalKeys {
            keys: local,
            vector: &[],
            devices: &[],
        },
        &AuthContext::default(),
        explained,
    )
}

/// [`quick_sign`] for a device that may hold Vector accounts' keys, with what
/// `ctx` says of those accounts so their signatures' places are known.
pub fn quick_sign_in(
    tx: &DecodedTx,
    local: &LocalKeys,
    ctx: &AuthContext,
    explained: &ExplainedTx,
) -> QuickSign {
    let status = signing_status_in(tx, local, ctx);
    let vetted = |program_id: &Pubkey| {
        explained.programs.iter().any(|line| {
            line.program_id == *program_id
                && matches!(line.origin, Some(IdlOrigin::Builtin | IdlOrigin::File))
        })
    };
    let mut reading = Reading::default();
    for instruction in &explained.instructions {
        reading.count(instruction, &vetted);
    }
    QuickSign {
        unread: reading.unread,
        unvetted: reading.unvetted,
        elsewhere: status.missing_elsewhere(),
        // A hardware wallet here adds its signature from the same press,
        // once the user confirms on the device.
        signable: status.signable + status.on_devices(),
        risky: risks_in(explained).len(),
    }
}

#[derive(Default)]
struct Reading {
    unread: usize,
    unvetted: usize,
}

impl Reading {
    fn count(&mut self, instruction: &ExplainedIx, vetted: &impl Fn(&Pubkey) -> bool) {
        match (&instruction.carried, &instruction.idl) {
            // An instruction this app opened is read by what it carries.
            (Carried::Opened(inner), _) => {
                for instruction in &inner.instructions {
                    self.count(instruction, vetted);
                }
            }
            // Its words are about the outside alone.
            (Carried::Unreadable, _) => self.unread += 1,
            // Extra accounts mean the program may read a layout the IDL does
            // not describe, and extra bytes an argument it does not show.
            (Carried::NotACarrier | Carried::StoredChange(_), Some(idl))
                if idl.unnamed_accounts == 0 && idl.undescribed_bytes.is_empty() =>
            {
                if !vetted(&instruction.program_id) {
                    self.unvetted += 1;
                }
            }
            (Carried::NotACarrier | Carried::StoredChange(_), _) => self.unread += 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{blockhash, compile, pk, transfer};
    use crate::idl::catalog::{IdlOrigin, IdlStore, MemoryBodies};
    use crate::keys::signer::{KeypairSigner, WalletSigner};
    use crate::review::explain::explain_transaction;
    use crate::review::signing::sign_locally;
    use crate::tx::decode::decode_v1_transaction;
    use crate::wallets::programmatic::{programmatic_signer_address, SignerNonce};
    use crate::wallets::relay::wrap_for_programmatic;
    use crate::wallets::squads::Squad;
    use solana_instruction::{AccountMeta, Instruction};
    use wallet_vault::store::MemoryStore;

    fn catalog() -> IdlStore<MemoryStore, MemoryBodies> {
        IdlStore::open(MemoryStore::new(), MemoryBodies::new()).with_builtins()
    }

    fn judge(wire: &[u8], local: &[Pubkey]) -> QuickSign {
        let tx = decode_v1_transaction(wire).unwrap();
        quick_sign(&tx, local, &explain_transaction(&catalog(), &tx))
    }

    #[test]
    fn saying_yes_to_what_is_not_held_is_counted_however_well_it_reads() {
        let payer = pk(1);
        let squad = Squad::v4(&pk(50));
        let vault = squad.vault(0);
        let vote = squad.approve(4, &payer);
        let payment = [transfer(vault, pk(2), 5)];

        let wire = compile(payer, vec![vote.clone()]).wire;
        let verdict = judge(&wire, &[payer]);
        assert_eq!((verdict.unread, verdict.risky), (0, 1));

        // One this very transaction stores and opens is held, so it is only read.
        let wire = compile(
            payer,
            vec![
                squad
                    .create_transaction(4, 0, &payment, &payer, &payer)
                    .unwrap(),
                squad.create_proposal(4, &payer, &payer),
                vote,
            ],
        )
        .wire;
        assert_eq!(judge(&wire, &[payer]).risky, 0);
    }

    /// A vote the chain checks is not blind, but it is still a vote: it is
    /// counted, so the request modal leaves it to Review and Sign.
    #[test]
    fn a_checked_vote_is_read_in_full_and_still_counted() {
        use crate::wallets::squads::{CheckForm, ProposalCheck, VoteAction};
        let payer = pk(1);
        let squad = Squad::v4(&pk(50));
        let vault = squad.vault(0);
        let check = ProposalCheck {
            form: CheckForm::TopLevel,
            squad,
            transaction_index: 4,
            vault_index: 0,
            vault,
            ephemeral_signers: 0,
            member: payer,
            action: VoteAction::Approve,
            instructions: vec![transfer(vault, pk(2), 5)],
        };
        let wire = compile(
            payer,
            vec![check.instruction(&[]), squad.approve(4, &payer)],
        )
        .wire;
        let verdict = judge(&wire, &[payer]);
        assert_eq!((verdict.unread, verdict.risky), (0, 1));
        assert!(verdict.completes());
    }

    #[test]
    fn what_hands_over_control_is_counted_however_well_it_reads() {
        let key = KeypairSigner::new_random();
        // A token approval, which the IDL that ships with the app reads in full.
        let approve = Instruction {
            program_id: crate::ids::TOKEN_PROGRAM_ID,
            accounts: vec![
                AccountMeta::new(pk(3), false),
                AccountMeta::new_readonly(pk(4), false),
                AccountMeta::new_readonly(key.pubkey(), true),
            ],
            data: [&[4u8][..], &1_000u64.to_le_bytes()].concat(),
        };
        let wire = compile(key.pubkey(), vec![approve]).wire;
        let verdict = judge(&wire, &[key.pubkey()]);
        assert_eq!(verdict.risky, 1);
        assert_eq!(verdict.unread, 0);
    }

    #[test]
    fn a_transfer_this_device_can_finish_is_allowed() {
        let key = KeypairSigner::new_random();
        let wire = compile(key.pubkey(), vec![transfer(key.pubkey(), pk(2), 5)]).wire;
        let verdict = judge(&wire, &[key.pubkey()]);
        assert_eq!(
            verdict,
            QuickSign {
                unread: 0,
                unvetted: 0,
                elsewhere: 0,
                signable: 1,
                risky: 0,
            }
        );
        assert!(verdict.allowed());

        // Once signed there is nothing left to add.
        let signed = sign_locally(&wire, &[&key as &dyn WalletSigner]).unwrap();
        let verdict = judge(&signed.wire, &[key.pubkey()]);
        assert!(verdict.cleartext() && !verdict.completes() && !verdict.allowed());
    }

    #[test]
    fn a_signature_from_elsewhere_sends_it_to_review() {
        let key = KeypairSigner::new_random();
        let wire = compile(key.pubkey(), vec![transfer(pk(7), pk(2), 5)]).wire;
        let verdict = judge(&wire, &[key.pubkey()]);
        assert_eq!((verdict.signable, verdict.elsewhere), (1, 1));
        assert!(verdict.cleartext() && !verdict.allowed());
        // A locked vault holds no key at all.
        let verdict = judge(&wire, &[]);
        assert_eq!((verdict.signable, verdict.elsewhere), (0, 2));
    }

    #[test]
    fn an_instruction_nothing_can_read_sends_it_to_review() {
        let key = KeypairSigner::new_random();
        let opaque = Instruction {
            program_id: pk(200),
            accounts: vec![AccountMeta::new(key.pubkey(), true)],
            data: vec![1, 2, 3],
        };
        let wire = compile(
            key.pubkey(),
            vec![transfer(key.pubkey(), pk(2), 5), opaque.clone(), opaque],
        )
        .wire;
        let verdict = judge(&wire, &[key.pubkey()]);
        assert_eq!(verdict.unread, 2);
        assert!(verdict.completes() && !verdict.cleartext() && !verdict.allowed());
        // Signed without a summary, it would still be complete.
        assert!(verdict.completes_leaving(0) && !verdict.allowed_leaving(0));

        // The System IDL does not know this tag either.
        let unknown = Instruction {
            program_id: crate::ids::SYSTEM_PROGRAM_ID,
            accounts: vec![AccountMeta::new(key.pubkey(), true)],
            data: vec![250, 0, 0, 0],
        };
        let wire = compile(key.pubkey(), vec![unknown]).wire;
        assert_eq!(judge(&wire, &[key.pubkey()]).unread, 1);
    }

    #[test]
    fn an_account_the_idl_does_not_describe_makes_the_instruction_unread() {
        let key = KeypairSigner::new_random();
        let mut padded = transfer(key.pubkey(), pk(2), 5);
        padded
            .accounts
            .push(AccountMeta::new_readonly(pk(9), false));
        let wire = compile(key.pubkey(), vec![padded]).wire;
        assert_eq!(judge(&wire, &[key.pubkey()]).unread, 1);
    }

    #[test]
    fn bytes_the_idl_does_not_describe_make_the_instruction_unread() {
        let key = KeypairSigner::new_random();
        let mut longer = transfer(key.pubkey(), pk(2), 5);
        longer.data.push(0);
        let wire = compile(key.pubkey(), vec![longer]).wire;
        assert_eq!(judge(&wire, &[key.pubkey()]).unread, 1);
    }

    #[test]
    fn an_idl_read_from_the_chain_explains_but_does_not_allow_signing_from_the_prompt() {
        let key = KeypairSigner::new_random();
        let wire = compile(key.pubkey(), vec![transfer(key.pubkey(), pk(2), 5)]).wire;
        let tx = decode_v1_transaction(&wire).unwrap();
        let system = include_bytes!("../../idls/system.json");
        let judged = |origin: IdlOrigin| {
            let mut catalog = catalog();
            catalog.import_with_origin(system, None, origin).unwrap();
            let explained = explain_transaction(&catalog, &tx);
            // Whatever its origin, the IDL puts the transfer in words.
            assert!(explained.instructions[0].idl.is_some());
            quick_sign(&tx, &[key.pubkey()], &explained)
        };

        for origin in [IdlOrigin::ProgramMetadata, IdlOrigin::Anchor] {
            let verdict = judged(origin);
            assert_eq!((verdict.unread, verdict.unvetted), (0, 1));
            assert!(verdict.cleartext() && verdict.completes());
            assert!(!verdict.vetted() && !verdict.allowed());
        }
        // The same file, put there by the user, counts.
        assert!(judged(IdlOrigin::File).allowed());
    }

    #[test]
    fn an_idl_from_the_chain_for_a_program_inside_an_authorization_is_counted_too() {
        let hot = KeypairSigner::new_random();
        let authority = KeypairSigner::new_random();
        let address = programmatic_signer_address(&authority.pubkey());
        let built = compile(hot.pubkey(), vec![transfer(address, pk(2), 5)]).wire;
        let wire = wrap_for_programmatic(
            &decode_v1_transaction(&built).unwrap(),
            &[authority.pubkey()],
            SignerNonce {
                account: pk(9),
                authority: address,
                value: blockhash(3),
            },
            hot.pubkey(),
            blockhash(1),
        )
        .unwrap();
        let tx = decode_v1_transaction(&wire).unwrap();
        let mut catalog = catalog();
        catalog
            .import_with_origin(
                include_bytes!("../../idls/system.json"),
                None,
                IdlOrigin::ProgramMetadata,
            )
            .unwrap();
        let verdict = quick_sign(
            &tx,
            &[hot.pubkey(), authority.pubkey()],
            &explain_transaction(&catalog, &tx),
        );
        // The transfer sits inside the signer's Execute.
        assert_eq!((verdict.unread, verdict.unvetted), (0, 1));
        assert!(!verdict.allowed());
    }

    #[test]
    fn an_authorization_is_read_by_what_it_carries() {
        let hot = KeypairSigner::new_random();
        let authority = KeypairSigner::new_random();
        let address = programmatic_signer_address(&authority.pubkey());
        let wrap = |instructions: Vec<Instruction>| {
            let built = compile(hot.pubkey(), instructions).wire;
            wrap_for_programmatic(
                &decode_v1_transaction(&built).unwrap(),
                &[authority.pubkey()],
                SignerNonce {
                    account: pk(9),
                    authority: address,
                    value: blockhash(3),
                },
                hot.pubkey(),
                blockhash(1),
            )
            .unwrap()
        };
        let both = [hot.pubkey(), authority.pubkey()];

        // The signer's Execute is opened. The transfer inside reads.
        let wire = wrap(vec![transfer(address, pk(2), 5)]);
        let verdict = judge(&wire, &both);
        assert_eq!(
            verdict,
            QuickSign {
                unread: 0,
                unvetted: 0,
                elsewhere: 0,
                signable: 2,
                risky: 0,
            }
        );
        // With the authority on another device, the payer has to wait.
        let verdict = judge(&wire, &[hot.pubkey()]);
        assert_eq!((verdict.signable, verdict.elsewhere), (0, 1));
        assert!(!verdict.allowed());

        // A stored Squads transaction is opened too, and the proposal that
        // goes with it reads with the Squads IDL the app ships.
        let squad = Squad::v4(&pk(50));
        let vault = squad.vault(0);
        let wire = wrap(vec![
            squad
                .create_transaction(1, 0, &[transfer(vault, pk(2), 5)], &address, &hot.pubkey())
                .unwrap(),
            squad.create_proposal(1, &address, &hot.pubkey()),
        ]);
        let verdict = judge(&wire, &both);
        assert_eq!(verdict.unread, 0);
        assert!(verdict.allowed());
    }

    #[test]
    fn a_vector_wrap_is_allowed_when_scheme_and_keys_are_local() {
        use crate::review::explain::{explain_with_note, DisplayNote};
        use crate::review::signing::LocalKeys;
        use crate::wallets::relay::{wrap_for_vector, AuthContext, VectorContext, VectorWrap};
        use crate::wallets::vector::{address, SchemeId, PROGRAM_ID};
        use solana_instruction::{AccountMeta, Instruction};

        let payer = KeypairSigner::new_random();
        let authority = KeypairSigner::new_random();
        let account = address(&PROGRAM_ID, SchemeId::Ed25519, authority.pubkey().as_ref()).unwrap();
        let built = compile(
            payer.pubkey(),
            vec![transfer(
                crate::wallets::vector::system_pda(&account),
                pk(2),
                5,
            )],
        )
        .wire;
        let wrap = VectorWrap {
            account,
            scheme: SchemeId::Ed25519,
            nonce: [3; 32],
            update: None,
        };
        let wire = wrap_for_vector(
            &decode_v1_transaction(&built).unwrap(),
            &[wrap],
            payer.pubkey(),
            blockhash(2),
            1_000,
        )
        .unwrap();
        let tx = decode_v1_transaction(&wire).unwrap();
        let known = [VectorContext {
            account,
            scheme: SchemeId::Ed25519,
            nonce: Some([3; 32]),
            key: Some(authority.pubkey().to_bytes().to_vec()),
            leaf_floor: 0,
            cannot_sign: None,
        }];
        let note = DisplayNote::default().with_vector_schemes(&known);
        let explained = explain_with_note(&catalog(), &tx, &note);
        let local = LocalKeys {
            keys: &[payer.pubkey()],
            vector: &[account],
            devices: &[],
        };
        let ctx = AuthContext { vector: &known };
        let verdict = quick_sign_in(&tx, &local, &ctx, &explained);
        assert_eq!(
            verdict,
            QuickSign {
                unread: 0,
                unvetted: 0,
                elsewhere: 0,
                signable: 2,
                risky: 0,
            }
        );
        assert!(verdict.allowed());

        // The Passthrough reads the same without the scheme.
        let blind = explain_transaction(&catalog(), &tx);
        assert_eq!(quick_sign_in(&tx, &local, &ctx, &blind), verdict);

        // An opaque instruction inside the Passthrough is unread too.
        let opaque = Instruction {
            program_id: pk(200),
            accounts: vec![AccountMeta::new(
                crate::wallets::vector::system_pda(&account),
                true,
            )],
            data: vec![1, 2, 3],
        };
        let built = compile(payer.pubkey(), vec![opaque]).wire;
        let wire = wrap_for_vector(
            &decode_v1_transaction(&built).unwrap(),
            &[VectorWrap {
                account,
                scheme: SchemeId::Ed25519,
                nonce: [3; 32],
                update: None,
            }],
            payer.pubkey(),
            blockhash(2),
            1_000,
        )
        .unwrap();
        let tx = decode_v1_transaction(&wire).unwrap();
        let explained = explain_with_note(&catalog(), &tx, &note);
        let verdict = quick_sign_in(&tx, &local, &ctx, &explained);
        assert_eq!(verdict.unread, 1);
        assert!(!verdict.allowed());
    }

    /// `instructions` as one transaction of `payer`, with every IDL the app
    /// ships, and the verdict on it.
    fn shipped(payer: Pubkey, instructions: Vec<Instruction>) -> (ExplainedTx, QuickSign) {
        let tx = decode_v1_transaction(&compile(payer, instructions).wire).unwrap();
        let catalog = crate::fixtures::shipped_catalog(crate::IdlNetwork::Mainnet);
        let explained = explain_transaction(&catalog, &tx);
        let verdict = quick_sign(&tx, &[payer], &explained);
        (explained, verdict)
    }

    /// A smart account's `executeTransactionSyncV2`, written out by hand, for
    /// vault 0 and one member. Unlike the first version's, its instructions
    /// number the accounts after the members that sign.
    fn sync_v2(squad: &Squad, member: Pubkey, payload: &[u8]) -> Instruction {
        let mut data = vec![0x5a, 0x51, 0xbb, 0x51, 0x27, 0x46, 0x80, 0x4e, 0, 1];
        data.extend(payload);
        Instruction {
            program_id: squad.program.program_id(),
            accounts: vec![
                AccountMeta::new(squad.address, false),
                AccountMeta::new_readonly(squad.program.program_id(), false),
                AccountMeta::new_readonly(member, true),
                AccountMeta::new(squad.vault(0), false),
                AccountMeta::new(pk(2), false),
                AccountMeta::new_readonly(crate::ids::SYSTEM_PROGRAM_ID, false),
            ],
            data,
        }
    }

    #[test]
    fn a_smart_accounts_second_execution_opens_to_what_its_vault_sends() {
        let me = pk(1);
        let squad = Squad::smart_account(7);
        let sent = transfer(squad.vault(0), pk(2), 5_000_000_000);
        // One instruction: program 2, accounts 0 and 1, sized data.
        let mut runs = vec![1, 2, 2, 0, 1, sent.data.len() as u8, 0];
        runs.extend(&sent.data);
        // The payload of instructions, sized: the first of two.
        let payload = |runs: &[u8]| [&[0][..], &(runs.len() as u32).to_le_bytes(), runs].concat();
        let (explained, verdict) = shipped(me, vec![sync_v2(&squad, me, &payload(&runs))]);
        let inner = explained.instructions[0].inner().expect("opened");
        assert_eq!(inner.instructions.len(), 1);
        assert_eq!(
            inner.instructions[0]
                .idl
                .as_ref()
                .unwrap()
                .interpolated_intent,
            explain_one_sentence(&sent)
        );
        assert_eq!(inner.instructions[0].accounts, [squad.vault(0), pk(2)]);
        assert_eq!((verdict.unread, verdict.risky), (0, 0));
        assert!(verdict.allowed());

        // Cut short, or naming an account that is not there, it does not open,
        // and neither does what a policy checks: here, 5 paid from a limit.
        let mut elsewhere = runs.clone();
        elsewhere[4] = 9;
        let limit = [&[1, 2][..], &5u64.to_le_bytes(), &[2; 32], &[9]].concat();
        for closed in [payload(&runs[..runs.len() - 1]), payload(&elsewhere), limit] {
            let (explained, verdict) = shipped(me, vec![sync_v2(&squad, me, &closed)]);
            assert!(explained.instructions[0].idl.is_some());
            assert!(explained.instructions[0].inner().is_none());
            assert_eq!(verdict.unread, 1);
            assert!(!verdict.allowed());
        }
    }

    fn explain_one_sentence(instruction: &Instruction) -> Option<String> {
        crate::review::explain::explain_instructions(&catalog(), std::slice::from_ref(instruction))
            [0]
        .idl
        .as_ref()?
        .interpolated_intent
        .clone()
    }

    /// The shipped IDL words each of these in full. None of what they carry is
    /// in those words, so none may be signed from them.
    #[test]
    fn what_carries_instructions_that_do_not_open_is_unread_however_it_is_worded() {
        let me = pk(1);
        let v4 = Squad::v4(&pk(50));
        let smart = Squad::smart_account(7);
        let stored = |squad: &Squad| {
            squad
                .create_transaction_with_tables(
                    4,
                    0,
                    &[transfer(squad.vault(0), pk(2), 5)],
                    &[(pk(90), vec![pk(2)])],
                    0,
                    &me,
                    &me,
                )
                .unwrap()
        };
        let mut buffer = hex::decode("f5c9716c253f1d59").unwrap();
        // Buffer 0, vault 0, a hash, a size, and the first bytes.
        buffer.extend([0, 0]);
        buffer.extend([7; 32]);
        buffer.extend(600u16.to_le_bytes());
        buffer.extend(4u32.to_le_bytes());
        buffer.extend([1, 2, 3, 4]);
        let buffer = Instruction {
            program_id: v4.program.program_id(),
            accounts: vec![
                AccountMeta::new_readonly(v4.address, false),
                AccountMeta::new(pk(60), false),
                AccountMeta::new_readonly(me, true),
                AccountMeta::new(me, true),
                AccountMeta::new_readonly(crate::ids::SYSTEM_PROGRAM_ID, false),
            ],
            data: buffer,
        };
        // Runs a proposal's instructions, with the payer's signature at hand.
        let realms = Instruction {
            program_id: crate::ids::REALMS_GOVERNANCE_PROGRAM_ID,
            accounts: vec![
                AccountMeta::new_readonly(pk(61), false),
                AccountMeta::new(pk(62), false),
                AccountMeta::new(pk(63), false),
                AccountMeta::new(pk(64), false),
                AccountMeta::new_readonly(pk(65), false),
                AccountMeta::new(me, true),
            ],
            data: vec![16],
        };
        for (what, instruction) in [
            ("v4, with a lookup table", stored(&v4)),
            ("smart account, with a lookup table", stored(&smart)),
            ("v4, in a buffer", buffer),
            ("a Realms execution", realms),
        ] {
            let (explained, verdict) = shipped(me, vec![instruction]);
            assert!(explained.instructions[0].idl.is_some(), "{what}");
            assert!(explained.instructions[0].inner().is_none(), "{what}");
            assert_eq!(verdict.unread, 1, "{what}");
            assert!(!verdict.allowed(), "{what}");
        }
    }

    /// Token's `Batch`: 255, then for each instruction how many accounts it
    /// takes, how long its data is, and the data.
    fn token_batch(
        program: Pubkey,
        accounts: Vec<AccountMeta>,
        runs: &[(u8, &[u8])],
    ) -> Instruction {
        let mut data = vec![255];
        for (count, instruction) in runs {
            data.extend([*count, instruction.len() as u8]);
            data.extend(*instruction);
        }
        Instruction {
            program_id: program,
            accounts,
            data,
        }
    }

    #[test]
    fn a_token_batch_is_judged_by_what_it_carries() {
        let me = pk(1);
        // The token account's owner becomes key 66.
        let hand_over = [&[6u8, 2, 1][..], &[66; 32]].concat();
        let mut pay = vec![12u8];
        pay.extend(1_000u64.to_le_bytes());
        pay.push(6);
        let payment = [
            AccountMeta::new(pk(3), false),
            AccountMeta::new_readonly(pk(5), false),
            AccountMeta::new(pk(4), false),
            AccountMeta::new_readonly(me, true),
        ];
        let handed = [
            AccountMeta::new(pk(3), false),
            AccountMeta::new_readonly(me, true),
        ];
        for program in [
            crate::ids::TOKEN_PROGRAM_ID,
            crate::ids::TOKEN_2022_PROGRAM_ID,
        ] {
            let judge = |accounts: &[AccountMeta], runs: &[(u8, &[u8])]| {
                shipped(me, vec![token_batch(program, accounts.to_vec(), runs)])
            };
            let (explained, verdict) = judge(&payment, &[(4, &pay)]);
            let inner = explained.instructions[0].inner().expect("opened");
            assert_eq!(inner.instructions[0].program_id, program);
            assert_eq!((verdict.unread, verdict.risky), (0, 0));

            // Behind a payment, with the accounts each one takes.
            let both = [&payment[..], &handed].concat();
            let (explained, verdict) = judge(&both, &[(4, &pay), (2, &hand_over)]);
            let inner = explained.instructions[0].inner().expect("opened");
            assert_eq!(inner.instructions[1].accounts, [pk(3), me]);
            assert_eq!((verdict.unread, verdict.risky), (0, 1));

            // An account no instruction takes changes nothing for the program,
            // which runs the batch as it is: the hand-over is still told.
            let more = [&handed[..], &[AccountMeta::new_readonly(pk(9), false)]].concat();
            assert_eq!(judge(&more, &[(2, &hand_over)]).1.risky, 1);

            // None of these runs, and none is opened.
            let nested = [&[255u8, 2, 35][..], &hand_over].concat();
            for (what, accounts, runs) in [
                ("nested", &handed[..], &[(2, &nested[..])][..]),
                ("empty", &handed, &[]),
                ("no data", &handed, &[(2, &[][..])]),
                ("too few accounts", &handed, &[(3, &hand_over)]),
            ] {
                let (explained, verdict) = judge(accounts, runs);
                assert!(explained.instructions[0].inner().is_none(), "{what}");
                assert_eq!(verdict.unread, 1, "{what}");
            }
            let mut cut = token_batch(program, handed.to_vec(), &[(2, &hand_over)]);
            cut.data.pop();
            let (explained, verdict) = shipped(me, vec![cut]);
            assert!(explained.instructions[0].inner().is_none());
            assert_eq!(verdict.unread, 1);
        }
    }
}

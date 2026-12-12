use super::*;
use crate::fixtures::{blockhash, pk, transfer};
use crate::keys::signer::{KeypairSigner, WalletSigner};

fn nonce(authority: Pubkey) -> SignerNonce {
    SignerNonce {
        account: pk(9),
        authority,
        value: blockhash(3),
    }
}

#[test]
fn the_derived_address_differs_from_the_key_and_is_stable() {
    let derived = programmatic_signer_address(&pk(1));
    assert_ne!(derived, pk(1));
    assert_eq!(derived, programmatic_signer_address(&pk(1)));
    assert_ne!(derived, programmatic_signer_address(&pk(2)));
    assert!(!derived.is_on_curve());
}

/// The CLI's golden `transaction-approval.txt`, at
/// solana-program/ed25519-programmatic-signer 634671a.
#[test]
fn the_derived_address_matches_the_programs_own_vector() {
    let authority: Pubkey = "AKnL4NNf3DGWZJS6cPknBuEGnVsV4A4m5tgebLHaRSZ9"
        .parse()
        .unwrap();
    assert_eq!(
        programmatic_signer_address(&authority).to_string(),
        "5xD3ZyZHZSBDgSCtTjsmbTucZ858V9pd7vSQeDvKwPpN"
    );
}

/// The vector of the program's own `derivations_match_frozen_vectors`, at
/// solana-program/ed25519-programmatic-signer 634671a.
#[test]
fn the_next_nonce_matches_the_programs_own_vector() {
    let next = authorization::derive_next_nonce(
        &Pubkey::new_from_array([1; 32]),
        &Pubkey::new_from_array([2; 32]),
        &"GgBaCs3NCBuZN12kCJgAW63ydqohFkHEdfdEXBPzLHq"
            .parse::<Hash>()
            .unwrap(),
        &[4; 32],
    );
    assert_eq!(
        Hash::new_from_array(next).to_string(),
        "rgbZ9Fp4bPiLtLk1n3PtY6TExCek2irAuPo8p4m5uoN"
    );
}

#[test]
fn the_message_starts_with_consume_nonce_and_lives_on_the_nonce() {
    let authority = pk(1);
    let derived = programmatic_signer_address(&authority);
    let authorization =
        Authorization::new(&[transfer(derived, pk(2), 5)], &[authority], nonce(derived)).unwrap();
    let message = &authorization.message;
    assert_eq!(message.lifetime_specifier, blockhash(3));
    assert_eq!(message.config, TransactionConfig::empty());
    // The derived address pays in the transfer, so it is the writable
    // signer; the authority only signs the message.
    assert_eq!(message.account_keys[..2], [derived, authority]);
    assert_eq!(message.header.num_required_signatures, 2);
    assert_eq!(message.header.num_readonly_signed_accounts, 1);

    let run = message_instructions(message);
    assert_eq!(run.len(), 2);
    assert_eq!(run[0].program_id, ED25519_SIGNER_PROGRAM_ID);
    assert_eq!(run[0].data, vec![CONSUME_NONCE_TAG]);
    let consume: Vec<_> = run[0]
        .accounts
        .iter()
        .map(|meta| (meta.pubkey, meta.is_signer, meta.is_writable))
        .collect();
    assert_eq!(consume, vec![(derived, true, true), (pk(9), false, true)]);
}

/// The message format needs a first writable signer. When the instructions
/// write to none, the authority carries the flag in the message, and the
/// `Execute` asks for no write lock on it.
#[test]
fn an_authority_is_listed_first_when_the_instructions_write_to_no_signer() {
    let authority = pk(1);
    let derived = programmatic_signer_address(&authority);
    let reads = Instruction {
        program_id: pk(30),
        accounts: vec![AccountMeta::new_readonly(derived, true)],
        data: vec![1],
    };
    let authorization = Authorization::new(&[reads], &[authority], nonce(derived)).unwrap();
    let message = &authorization.message;
    assert_eq!(message.account_keys[..2], [authority, derived]);
    assert_eq!(message.header.num_readonly_signed_accounts, 1);

    let submit = authorization
        .submit_instruction_unsigned(&BTreeMap::new())
        .unwrap();
    assert_eq!(submit.accounts[0].pubkey, authority);
    assert!(!submit.accounts[0].is_writable && !submit.accounts[0].is_signer);
    // What runs still sees the derived address as a read-only signer.
    let run = Submission::parse(&submit).unwrap().instructions();
    assert_eq!(
        run[0].accounts,
        vec![AccountMeta::new_readonly(derived, true)]
    );
}

#[test]
fn an_authority_signs_the_message_and_a_plain_signer_is_forwarded() {
    let authority = KeypairSigner::new_random();
    let derived = programmatic_signer_address(&authority.pubkey());
    let funder = pk(7);
    let authorization = Authorization::new(
        &[transfer(derived, pk(2), 5), transfer(funder, pk(2), 5)],
        &[authority.pubkey()],
        nonce(derived),
    )
    .unwrap();

    assert_eq!(authorization.authorities, vec![authority.pubkey()]);
    assert_eq!(authorization.forwarded, vec![funder]);

    let signature = authorization.sign(&authority).unwrap();
    let submit = authorization
        .submit_instruction(&BTreeMap::from([(authority.pubkey(), signature)]))
        .unwrap();
    assert_eq!(submit.program_id, ED25519_SIGNER_PROGRAM_ID);
    assert_eq!(submit.data[0], EXECUTE_TAG);
    // The keys are the instruction's accounts, in the message's order.
    let keys: Vec<Pubkey> = submit.accounts.iter().map(|meta| meta.pubkey).collect();
    assert_eq!(keys, authorization.message.account_keys);
    let signers: Vec<Pubkey> = submit
        .accounts
        .iter()
        .filter(|meta| meta.is_signer)
        .map(|meta| meta.pubkey)
        .collect();
    assert_eq!(signers, vec![funder]);
}

/// A signature made over one authorization does not fit the next one, and
/// the next nonce depends on the whole message.
#[test]
fn the_next_nonce_follows_from_the_message() {
    let authority = pk(1);
    let derived = programmatic_signer_address(&authority);
    let build = |lamports| {
        Authorization::new(
            &[transfer(derived, pk(2), lamports)],
            &[authority],
            nonce(derived),
        )
        .unwrap()
    };
    let (first, other) = (build(5), build(6));
    let next = first.next_nonce();
    assert_eq!((next.account, next.authority), (pk(9), derived));
    assert_ne!(next.value, first.nonce.value);
    assert_ne!(next.value, other.next_nonce().value);
    assert_eq!(next, build(5).next_nonce());
}

#[test]
fn a_missing_wrong_or_foreign_signature_is_refused() {
    let authority = KeypairSigner::new_random();
    let stranger = KeypairSigner::new_random();
    let derived = programmatic_signer_address(&authority.pubkey());
    let authorization = Authorization::new(
        &[transfer(derived, pk(2), 5)],
        &[authority.pubkey()],
        nonce(derived),
    )
    .unwrap();

    assert_eq!(
        authorization.submit_instruction(&BTreeMap::new()),
        Err(ProgrammaticError::MissingSignature(authority.pubkey()))
    );
    let wrong = stranger
        .try_sign_message(&authorization.signing_bytes())
        .unwrap();
    assert_eq!(
        authorization.submit_instruction(&BTreeMap::from([(authority.pubkey(), wrong)])),
        Err(ProgrammaticError::BadSignature(authority.pubkey()))
    );
    assert_eq!(
        authorization.sign(&stranger),
        Err(ProgrammaticError::NotAnAuthority(stranger.pubkey()))
    );
}

#[test]
fn a_submit_reads_back_and_takes_a_late_signature() {
    let authority = KeypairSigner::new_random();
    let derived = programmatic_signer_address(&authority.pubkey());
    let funder = pk(7);
    let inner = [transfer(derived, pk(2), 5), transfer(funder, pk(2), 5)];
    let authorization = Authorization::new(&inner, &[authority.pubkey()], nonce(derived)).unwrap();

    // Built before the authority has signed: full size, nothing valid.
    let mut submit = authorization
        .submit_instruction_unsigned(&BTreeMap::new())
        .unwrap();
    let read = Submission::parse(&submit).unwrap();
    assert_eq!(read.signing_bytes, authorization.signing_bytes());
    assert_eq!(
        read.authorities().collect::<Vec<_>>(),
        vec![(authority.pubkey(), false)]
    );
    assert!(read
        .signers
        .iter()
        .any(|signer| signer.pubkey == funder && signer.role == SubmitRole::Forwarded));

    // What it runs reads back, without the `ConsumeNonce` before it.
    assert_eq!(
        read.nonce(),
        SignerNonce {
            account: pk(9),
            authority: derived,
            value: blockhash(3),
        }
    );
    assert_eq!(read.instructions(), inner);

    // A stranger's signature is refused and leaves the data alone.
    let stranger = KeypairSigner::new_random();
    let wrong = stranger.try_sign_message(&read.signing_bytes).unwrap();
    let before = submit.data.clone();
    let keys: Vec<Pubkey> = submit.accounts.iter().map(|meta| meta.pubkey).collect();
    assert_eq!(
        fill_submit_signature(&keys, &mut submit.data, &authority.pubkey(), &wrong),
        Err(ProgrammaticError::BadSignature(authority.pubkey()))
    );
    assert_eq!(
        fill_submit_signature(&keys, &mut submit.data, &stranger.pubkey(), &wrong),
        Err(ProgrammaticError::NotAnAuthority(stranger.pubkey()))
    );
    assert_eq!(submit.data, before);

    // The authority's own signature turns it into the signed instruction.
    let signature = authorization.sign(&authority).unwrap();
    fill_submit_signature(&keys, &mut submit.data, &authority.pubkey(), &signature).unwrap();
    let signed = authorization
        .submit_instruction(&BTreeMap::from([(authority.pubkey(), signature)]))
        .unwrap();
    assert_eq!(submit, signed);
    assert_eq!(
        Submission::parse(&submit)
            .unwrap()
            .authorities()
            .collect::<Vec<_>>(),
        vec![(authority.pubkey(), true)]
    );
}

#[test]
fn bytes_that_are_not_an_execute_are_not_read() {
    assert_eq!(Submission::parse_parts(&[], &[]), None);
    assert_eq!(
        Submission::parse_parts(&[pk(1)], &[EXECUTE_TAG, 1, 1, 2, 3]),
        None
    );
    let authority = KeypairSigner::new_random();
    let derived = programmatic_signer_address(&authority.pubkey());
    let authorization = Authorization::new(
        &[transfer(derived, pk(2), 5)],
        &[authority.pubkey()],
        nonce(derived),
    )
    .unwrap();
    let submit = authorization
        .submit_instruction_unsigned(&BTreeMap::new())
        .unwrap();
    assert!(Submission::parse(&submit).is_some());

    // Bytes after the instructions are not part of what was signed.
    let mut longer = submit.clone();
    longer.data.push(0);
    assert_eq!(Submission::parse(&longer), None);
    // A length written in more bytes than it needs is another encoding of
    // the same message: the instruction is read one way only.
    let mut padded = submit.clone();
    let consume = padded.data.len()
        - authorization
            .message
            .instructions
            .iter()
            .map(|ix| 3 + ix.accounts.len() + ix.data.len())
            .sum::<usize>();
    assert_eq!(padded.data[consume + 1], 2);
    padded.data.splice(consume + 1..consume + 2, [0x82, 0x00]);
    assert_eq!(Submission::parse(&padded), None);
    // Without `ConsumeNonce` first it is not something the program runs.
    let mut other = submit.clone();
    let tag = other.data.len() - authorization.message.instructions[1].data.len() - 5 - 1;
    assert_eq!(other.data[tag], CONSUME_NONCE_TAG);
    other.data[tag] = INITIALIZE_NONCE_TAG;
    assert_eq!(Submission::parse(&other), None);
    // An account moved changes the message the signatures are over.
    let mut moved = submit;
    moved.accounts.swap(0, 1);
    assert_ne!(
        Submission::parse(&moved).map(|read| read.signing_bytes),
        Some(authorization.signing_bytes())
    );
}

#[test]
fn an_authority_nothing_needs_is_refused() {
    let authority = pk(1);
    let err =
        Authorization::new(&[transfer(pk(7), pk(2), 5)], &[authority], nonce(pk(7))).unwrap_err();
    assert_eq!(
        err,
        ProgrammaticError::UnusedAuthority {
            authority,
            derived: programmatic_signer_address(&authority),
        }
    );
}

#[test]
fn a_nonce_account_is_read_from_its_72_bytes() {
    let mut data = vec![0u8; SIGNER_NONCE_LEN];
    assert_eq!(SignerNonce::parse(pk(9), &data), None);
    data[..32].fill(3);
    data[32..64].fill(5);
    data[64..].copy_from_slice(&42u64.to_le_bytes());
    assert_eq!(
        SignerNonce::parse(pk(9), &data),
        Some(SignerNonce {
            account: pk(9),
            authority: pk(5),
            value: blockhash(3),
        })
    );
    assert_eq!(SignerNonce::parse(pk(9), &data[1..]), None);
}

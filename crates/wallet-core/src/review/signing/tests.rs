use super::*;
use crate::fixtures::{blockhash, compile, pk, transfer};
use crate::keys::signer::KeypairSigner;
use crate::tx::builder::compile_v1;
use crate::tx::decode::decode_v1_transaction;
use crate::wallets::hardware::HardwareVendor;
use crate::wallets::programmatic::{programmatic_signer_address, SignerNonce};
use crate::wallets::relay::wrap_for_programmatic;

fn states(status: &SigningStatus) -> Vec<SignerState> {
    status.lines.iter().map(|line| line.state).collect()
}

#[test]
fn an_ordinary_transaction_is_signed_by_whoever_holds_a_key() {
    let payer = KeypairSigner::new_random();
    let other = KeypairSigner::new_random();
    let wire = compile(payer.pubkey(), vec![transfer(other.pubkey(), pk(2), 5)]).wire;
    let tx = decode_v1_transaction(&wire).unwrap();

    let status = signing_status(&tx, &[payer.pubkey()]);
    assert_eq!(
        status.lines.iter().map(|l| l.role).collect::<Vec<_>>(),
        vec![SignerRole::FeePayer, SignerRole::Signer]
    );
    assert_eq!(
        states(&status),
        vec![SignerState::Local, SignerState::Missing]
    );
    assert_eq!((status.signable, status.missing_elsewhere()), (1, 1));
    assert!(!status.waiting_for_authority && !status.complete());

    let signed = sign_locally(&wire, &[&payer as &dyn WalletSigner]).unwrap();
    assert_eq!((signed.authorizations, signed.signatures), (0, 1));
    let status = signing_status(
        &decode_v1_transaction(&signed.wire).unwrap(),
        &[payer.pubkey()],
    );
    assert_eq!(
        states(&status),
        vec![SignerState::Signed, SignerState::Missing]
    );
    assert_eq!(status.signable, 0);
    // Nothing more for this device.
    assert!(matches!(
        sign_locally(&signed.wire, &[&payer as &dyn WalletSigner]),
        Err(SignError::NoLocalSigner)
    ));

    let both = sign_locally(&signed.wire, &[&other as &dyn WalletSigner]).unwrap();
    assert!(signing_status(&decode_v1_transaction(&both.wire).unwrap(), &[]).complete());
}

fn wrapped(hot: &KeypairSigner, authority: &KeypairSigner) -> Vec<u8> {
    wrapped_for(hot, &[authority])
}

/// A transfer out of each authority's programmatic signer, in one
/// authorization on the first one's nonce, relayed by `hot`.
fn wrapped_for(hot: &KeypairSigner, authorities: &[&KeypairSigner]) -> Vec<u8> {
    let keys: Vec<Pubkey> = authorities.iter().map(|key| key.pubkey()).collect();
    let addresses: Vec<Pubkey> = keys.iter().map(programmatic_signer_address).collect();
    let built = compile_v1(
        hot.pubkey(),
        addresses
            .iter()
            .map(|address| transfer(*address, pk(2), 5))
            .collect(),
        None,
        Some(blockhash(1)),
    )
    .unwrap();
    wrap_for_programmatic(
        &decode_v1_transaction(&built.wire).unwrap(),
        &keys,
        SignerNonce {
            account: pk(9),
            authority: addresses[0],
            value: blockhash(3),
        },
        hot.pubkey(),
        blockhash(1),
    )
    .unwrap()
}

#[test]
fn the_payer_waits_until_every_authority_elsewhere_has_signed() {
    let hot = KeypairSigner::new_random();
    let (a, b) = (KeypairSigner::new_random(), KeypairSigner::new_random());
    let wire = wrapped_for(&hot, &[&a, &b]);
    let status = signing_status(&decode_v1_transaction(&wire).unwrap(), &[hot.pubkey()]);
    assert_eq!(status.total(), 3);
    assert_eq!(status.authorizations_elsewhere(), 2);
    assert_eq!(status.signable, 0);
    assert!(status.waiting_for_authority);

    // One of the two arrives. The payer still waits for the other.
    let one = sign_locally(&wire, &[&a as &dyn WalletSigner]).unwrap();
    assert_eq!((one.authorizations, one.signatures), (1, 0));
    let status = signing_status(&decode_v1_transaction(&one.wire).unwrap(), &[hot.pubkey()]);
    assert_eq!(status.authorizations_elsewhere(), 1);
    assert_eq!(status.signable, 0);
    assert!(status.waiting_for_authority);

    let both = sign_locally(&one.wire, &[&b as &dyn WalletSigner]).unwrap();
    let status = signing_status(&decode_v1_transaction(&both.wire).unwrap(), &[hot.pubkey()]);
    assert_eq!(status.authorizations_elsewhere(), 0);
    // The payer's own missing signature is not an authorization.
    assert_eq!((status.signable, status.waiting_for_authority), (1, false));
}

#[test]
fn with_one_authority_here_and_one_elsewhere_sign_fills_only_its_own() {
    let hot = KeypairSigner::new_random();
    let (here, away) = (KeypairSigner::new_random(), KeypairSigner::new_random());
    let wire = wrapped_for(&hot, &[&here, &away]);
    let local = [hot.pubkey(), here.pubkey()];
    let status = signing_status(&decode_v1_transaction(&wire).unwrap(), &local);
    assert_eq!(status.signable, 1);
    assert_eq!(status.authorizations_elsewhere(), 1);
    assert!(status.waiting_for_authority);

    let done = sign_locally(&wire, &[&hot as &dyn WalletSigner, &here]).unwrap();
    assert_eq!((done.authorizations, done.signatures), (1, 0));
    let status = signing_status(&decode_v1_transaction(&done.wire).unwrap(), &local);
    assert_eq!((status.signable, status.authorizations_elsewhere()), (0, 1));
}

#[test]
fn the_payer_waits_for_an_authority_that_is_elsewhere() {
    let hot = KeypairSigner::new_random();
    let authority = KeypairSigner::new_random();
    let wire = wrapped(&hot, &authority);
    let tx = decode_v1_transaction(&wire).unwrap();

    // The relaying device: it holds the payer's key only.
    let status = signing_status(&tx, &[hot.pubkey()]);
    assert_eq!(
        status.lines[0].role,
        SignerRole::Authority {
            address: programmatic_signer_address(&authority.pubkey())
        }
    );
    assert_eq!(
        states(&status),
        vec![SignerState::Missing, SignerState::Local]
    );
    assert_eq!(status.signable, 0);
    assert!(status.waiting_for_authority);
    assert!(matches!(
        sign_locally(&wire, &[&hot as &dyn WalletSigner]),
        Err(SignError::NoLocalSigner)
    ));

    // The device with the authority key: one thing to sign, and it does
    // not need the payer.
    let status = signing_status(&tx, &[authority.pubkey()]);
    assert_eq!(
        states(&status),
        vec![SignerState::Local, SignerState::Missing]
    );
    assert_eq!(status.signable, 1);
    assert!(!status.waiting_for_authority);
    let cold = sign_locally(&wire, &[&authority as &dyn WalletSigner]).unwrap();
    assert_eq!((cold.authorizations, cold.signatures), (1, 0));

    // Back on the relaying device the payer can now sign.
    let tx = decode_v1_transaction(&cold.wire).unwrap();
    let status = signing_status(&tx, &[hot.pubkey()]);
    assert_eq!(
        states(&status),
        vec![SignerState::Signed, SignerState::Local]
    );
    assert_eq!(status.signable, 1);
    assert!(!status.waiting_for_authority);
    let done = sign_locally(&cold.wire, &[&hot as &dyn WalletSigner]).unwrap();
    assert_eq!((done.authorizations, done.signatures), (0, 1));
    assert!(signing_status(&decode_v1_transaction(&done.wire).unwrap(), &[]).complete());
}

#[test]
fn a_device_with_both_keys_signs_the_authorization_then_the_transaction() {
    let hot = KeypairSigner::new_random();
    let authority = KeypairSigner::new_random();
    let wire = wrapped(&hot, &authority);
    let keys = [hot.pubkey(), authority.pubkey()];
    let status = signing_status(&decode_v1_transaction(&wire).unwrap(), &keys);
    assert_eq!(status.signable, 2);
    let signers = [&hot as &dyn WalletSigner, &authority];

    // The authorization changes what runs, so the transaction is simulated
    // again before anything signs over its limits: a press of its own.
    let first = sign_locally(&wire, &signers).unwrap();
    assert_eq!(
        (first.authorizations, first.signatures, first.dropped),
        (1, 0, 0)
    );
    assert!(first.transaction_next);
    let status = signing_status(&decode_v1_transaction(&first.wire).unwrap(), &keys);
    assert!(!status.complete());
    assert_eq!(next_step(&status), NextSignature::Transaction);

    let second = sign_locally(&first.wire, &signers).unwrap();
    assert_eq!(
        (second.authorizations, second.signatures, second.dropped),
        (0, 1, 0)
    );
    assert!(!second.transaction_next);
    assert!(signing_status(&decode_v1_transaction(&second.wire).unwrap(), &keys).complete());
}

#[test]
fn an_authorization_alone_is_not_followed_by_a_transaction_this_device_cannot_sign() {
    let hot = KeypairSigner::new_random();
    let authority = KeypairSigner::new_random();
    let wire = wrapped(&hot, &authority);
    let done = sign_locally(&wire, &[&authority as &dyn WalletSigner]).unwrap();
    assert_eq!((done.authorizations, done.signatures), (1, 0));
    assert!(!done.transaction_next);
}

#[test]
fn next_step_follows_authorizations_then_the_transaction() {
    let payer = KeypairSigner::new_random();
    let other = KeypairSigner::new_random();
    let wire = compile(payer.pubkey(), vec![transfer(other.pubkey(), pk(2), 5)]).wire;
    let tx = decode_v1_transaction(&wire).unwrap();
    let status = signing_status(&tx, &[payer.pubkey()]);
    assert_eq!(next_step(&status), NextSignature::Transaction);
    assert_eq!(tx_lifetime(&tx), TxLifetime::Blockhash(tx.lifetime));

    let hot = KeypairSigner::new_random();
    let authority = KeypairSigner::new_random();
    let wire = wrapped(&hot, &authority);
    let tx = decode_v1_transaction(&wire).unwrap();
    let before = signing_status(&tx, &[authority.pubkey()]);
    assert_eq!(next_step(&before), NextSignature::Authorization);
    assert!(matches!(tx_lifetime(&tx), TxLifetime::Blockhash(_)));

    let cold = sign_locally(&wire, &[&authority as &dyn WalletSigner]).unwrap();
    let after = signing_status(&decode_v1_transaction(&cold.wire).unwrap(), &[hot.pubkey()]);
    assert_eq!(next_step(&after), NextSignature::Transaction);

    let done = sign_locally(&cold.wire, &[&hot as &dyn WalletSigner]).unwrap();
    let complete = signing_status(&decode_v1_transaction(&done.wire).unwrap(), &[]);
    assert_eq!(next_step(&complete), NextSignature::Nothing);
}

#[test]
fn a_vector_authority_row_names_the_key_then_the_account() {
    use crate::keys::signer::WalletSigner;
    use crate::wallets::relay::{wrap_for_vector, AuthContext, VectorContext, VectorWrap};
    use crate::wallets::vector::{address, SchemeId, PROGRAM_ID};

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
    let wire = wrap_for_vector(
        &decode_v1_transaction(&built).unwrap(),
        &[VectorWrap {
            account,
            scheme: SchemeId::Ed25519,
            key: authority.pubkey().to_bytes().to_vec(),
            nonce: [3; 32],
            next_key: None,
        }],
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
    let status = signing_status_in(
        &tx,
        &LocalKeys {
            keys: &[payer.pubkey()],
            vector: &[account],
            devices: &[],
        },
        &AuthContext { vector: &known },
    );
    let line = &status.lines[0];
    assert_eq!(line.authority_chip(), authority.pubkey());
    // The row names the wallet's address, the account's system PDA.
    assert_eq!(
        line.role,
        SignerRole::Authority {
            address: crate::wallets::vector::system_pda(&account)
        }
    );
    assert_ne!(line.authority_chip(), account);
}

#[test]
fn tx_lifetime_names_a_durable_nonce_account() {
    use crate::tx::builder::NonceSpec;

    let payer = KeypairSigner::new_random();
    let nonce = pk(4);
    let wire = compile_v1(
        payer.pubkey(),
        vec![transfer(payer.pubkey(), pk(2), 5)],
        Some(NonceSpec {
            account: nonce,
            authority: payer.pubkey(),
            hash: blockhash(7),
        }),
        None,
    )
    .unwrap()
    .wire;
    let tx = decode_v1_transaction(&wire).unwrap();
    assert!(tx.uses_durable_nonce);
    assert_eq!(
        tx_lifetime(&tx),
        TxLifetime::DurableNonce { account: nonce }
    );
}

#[test]
fn only_the_keys_a_transaction_asks_for_are_asked_for() {
    // Two signers, one of them not the payer.
    let wire = compile(pk(1), vec![transfer(pk(2), pk(3), 5)]).wire;
    assert_eq!(keys_asked_for(&wire).unwrap(), [pk(1), pk(2)]);

    // Unreadable bytes ask for nothing.
    assert!(keys_asked_for(b"not a transaction").is_err());

    // An `Execute`'s authority signs an authorization, and is not among the
    // transaction's signers.
    let payer = KeypairSigner::new_random();
    let authority = KeypairSigner::new_random();
    let address = programmatic_signer_address(&authority.pubkey());
    let inner = compile(payer.pubkey(), vec![transfer(address, pk(2), 5)]).wire;
    let wrapped = wrap_for_programmatic(
        &decode_v1_transaction(&inner).unwrap(),
        &[authority.pubkey()],
        SignerNonce {
            account: pk(9),
            authority: address,
            value: blockhash(3),
        },
        payer.pubkey(),
        blockhash(1),
    )
    .unwrap();
    let asked = keys_asked_for(&wrapped).unwrap();
    assert!(asked.contains(&payer.pubkey()), "{asked:?}");
    assert!(asked.contains(&authority.pubkey()), "{asked:?}");
    assert!(!asked.contains(&address), "{asked:?}");

    // What is built from them signs what every key on the device would have.
    let unrelated = KeypairSigner::new_random();
    let every: [&dyn WalletSigner; 3] = [&payer, &authority, &unrelated];
    let only: Vec<&dyn WalletSigner> = every
        .iter()
        .copied()
        .filter(|key| asked.contains(&key.pubkey()))
        .collect();
    assert_eq!(only.len(), 2);
    let with_all = sign_locally(&wrapped, &every).unwrap();
    let with_only = sign_locally(&wrapped, &only).unwrap();
    assert_eq!(with_all, with_only);
}

#[test]
fn a_key_on_a_hardware_wallet_here_signs_on_the_device_after_the_vault() {
    let payer = KeypairSigner::new_random();
    let ledger = KeypairSigner::new_random();
    let away = KeypairSigner::new_random();
    let wire = compile(
        payer.pubkey(),
        vec![
            transfer(ledger.pubkey(), pk(2), 5),
            transfer(away.pubkey(), pk(2), 5),
        ],
    )
    .wire;
    let tx = decode_v1_transaction(&wire).unwrap();
    let devices = [(ledger.pubkey(), HardwareVendor::Ledger)];
    let local = LocalKeys {
        keys: &[payer.pubkey()],
        vector: &[],
        devices: &devices,
    };
    let status = signing_status_in(&tx, &local, &AuthContext::default());
    let line_of = |key: Pubkey| {
        status
            .lines
            .iter()
            .find(|line| line.key == SignerKey::Key(key))
            .unwrap()
    };
    assert_eq!(line_of(payer.pubkey()).state, SignerState::Local);
    assert_eq!(line_of(away.pubkey()).state, SignerState::Missing);
    let on_ledger = line_of(ledger.pubkey());
    assert_eq!(on_ledger.state, SignerState::Device);
    assert_eq!(on_ledger.on_device, Some(HardwareVendor::Ledger));
    assert!(on_ledger.held_here);
    // The vault signs one, the device one, and one comes from elsewhere.
    assert_eq!(status.signable, 1);
    assert_eq!(status.on_devices(), 1);
    assert_eq!(status.missing_elsewhere(), 1);

    let steps = sign_steps(
        &status,
        &SignStepInputs {
            needs_rebuild: false,
            rebuilt: false,
            simulation: SimulationStage::Succeeded,
            finish: SignFinish::Submit,
            finished: false,
            expired: false,
            refreshes_on_sign: false,
            left_for_site: 0,
        },
    );
    let kinds: Vec<SignStepKind> = steps.iter().map(|step| step.kind).collect();
    assert_eq!(
        kinds,
        vec![
            SignStepKind::Simulate,
            SignStepKind::SignTransaction,
            SignStepKind::SignOnDevice {
                vendor: Some(HardwareVendor::Ledger)
            },
            SignStepKind::CollectSignatures,
            SignStepKind::Submit,
        ]
    );
}

#[test]
fn a_hardware_wallet_alone_hides_the_steps_as_a_hot_key_does() {
    let ledger = KeypairSigner::new_random();
    let wire = compile(ledger.pubkey(), vec![transfer(ledger.pubkey(), pk(2), 5)]).wire;
    let tx = decode_v1_transaction(&wire).unwrap();
    let devices = [(ledger.pubkey(), HardwareVendor::Trezor)];
    let status = signing_status_in(
        &tx,
        &LocalKeys {
            keys: &[],
            vector: &[],
            devices: &devices,
        },
        &AuthContext::default(),
    );
    let steps = sign_steps(
        &status,
        &SignStepInputs {
            needs_rebuild: false,
            rebuilt: false,
            simulation: SimulationStage::Succeeded,
            finish: SignFinish::Submit,
            finished: false,
            expired: false,
            refreshes_on_sign: false,
            left_for_site: 0,
        },
    );
    assert!(only_simulate_and_sign(&steps));
    assert_eq!(status.missing_elsewhere(), 0);
}

#[test]
fn a_seed_vault_alone_signs_without_the_vault() {
    let phone = KeypairSigner::new_random();
    let hot = KeypairSigner::new_random();
    let devices = [(phone.pubkey(), HardwareVendor::SeedVault)];
    let status_of = |wire: &[u8], keys: &[Pubkey]| {
        signing_status_in(
            &decode_v1_transaction(wire).unwrap(),
            &LocalKeys {
                keys,
                vector: &[],
                devices: &devices,
            },
            &AuthContext::default(),
        )
    };

    // The Seed Vault pays and signs alone: the vault stays locked.
    let alone = compile(phone.pubkey(), vec![transfer(phone.pubkey(), pk(2), 5)]).wire;
    assert!(!status_of(&alone, &[hot.pubkey()]).needs_vault());

    // A key of the vault signs too: it has to open.
    let with_hot = compile(hot.pubkey(), vec![transfer(phone.pubkey(), pk(2), 5)]).wire;
    assert!(status_of(&with_hot, &[hot.pubkey()]).needs_vault());

    // Nothing on a device of this vault: as before, it asks for the vault.
    let elsewhere = compile(pk(9), vec![transfer(pk(9), pk(2), 5)]).wire;
    assert!(status_of(&elsewhere, &[]).needs_vault());
}

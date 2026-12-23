use super::*;
use app_core::bridge::BridgeAnswer;
use app_core::testing::{kit, Kit};
use std::time::Duration;

const SITE: &str = "https://dapp.example";

fn attached() -> (Kit, Bridge) {
    let kit = kit();
    let bridge = Bridge::for_apps();
    bridge.attach(kit.core.public());
    (kit, bridge)
}

fn dapp() -> AppIdentity {
    AppIdentity {
        name: Some("Dapp".into()),
        uri: Some(format!("{SITE}/app?x=1")),
        package: Some("example.dapp".into()),
    }
}

fn account() -> Pubkey {
    Pubkey::new_from_array([7; 32])
}

fn shareable(pubkey: Pubkey) -> wallet_core::ShareableAccount {
    wallet_core::ShareableAccount {
        pubkey,
        label: "Main".into(),
        contract: false,
        summary: String::new(),
        on_device: None,
        offered: true,
    }
}

/// The head of the queue, once something waits there.
fn waiting_id(kit: &Kit) -> String {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(head) = kit.core.slices().bridge.get().pending().first() {
            return head.id.clone();
        }
        assert!(
            std::time::Instant::now() < deadline,
            "nothing reached the queue"
        );
        std::thread::yield_now();
    }
}

/// Authorize `account()` for the dapp the way the connect modal does.
fn authorized(kit: &Kit, bridge: &Bridge, remember: bool) -> AppAnswer {
    let session = bridge.app_session(dapp());
    let asking = std::thread::spawn(move || session.answer(AppCall::Authorize { sign_in: None }));
    let id = waiting_id(kit);
    assert!(kit
        .core
        .bridge_connect(&id, vec![shareable(account())], remember));
    asking.join().unwrap()
}

fn legacy_transfer(payer: &Pubkey) -> Vec<u8> {
    let mut message = solana_message::Message::new(
        &[solana_system_interface::instruction::transfer(
            payer,
            &Pubkey::new_from_array([2; 32]),
            1,
        )],
        Some(payer),
    );
    message.recent_blockhash = solana_hash::Hash::new_from_array([1; 32]);
    wincode::serialize(&solana_transaction::versioned::VersionedTransaction {
        signatures: vec![solana_signature::Signature::default()].into(),
        message: solana_message::VersionedMessage::Legacy(message),
    })
    .unwrap()
}

#[test]
fn an_app_is_filed_under_the_site_it_gives_or_else_its_package() {
    assert_eq!(dapp().origin().as_deref(), Some(SITE));
    let upper = AppIdentity {
        uri: Some("HTTPS://Dapp.Example:8443".into()),
        ..AppIdentity::default()
    };
    assert_eq!(upper.origin().as_deref(), Some("https://dapp.example:8443"));
    let native = AppIdentity {
        uri: Some("dapp://home".into()),
        package: Some("example.dapp".into()),
        ..AppIdentity::default()
    };
    assert_eq!(
        native.origin().as_deref(),
        Some("android-app://example.dapp")
    );
    // Something odd in the authority, and no package to fall back on.
    let odd = AppIdentity {
        uri: Some("https://user@dapp.example".into()),
        ..AppIdentity::default()
    };
    assert_eq!(odd.origin(), None);
    let junk = AppIdentity {
        package: Some("a/b".into()),
        ..AppIdentity::default()
    };
    assert_eq!(junk.origin(), None);
}

#[test]
fn requests_read_as_mwa_bridge_hands_them_over() {
    let call: AppCall = serde_json::from_str(
        r#"{"method":"signAndSend","accounts":["11111111111111111111111111111111"],"chain":"solana:devnet","payloads":["AQ=="],"commitment":"confirmed","serial":true}"#,
    )
    .unwrap();
    assert_eq!(
        call,
        AppCall::SignAndSend {
            accounts: vec!["11111111111111111111111111111111".into()],
            chain: "solana:devnet".into(),
            payloads: vec!["AQ==".into()],
            commitment: Some("confirmed".into()),
            serial: true,
        }
    );
    let call: AppCall =
        serde_json::from_str(r#"{"method":"authorize","signIn":{"domain":"dapp.example"}}"#)
            .unwrap();
    assert!(matches!(call, AppCall::Authorize { sign_in: Some(_) }));
    let identity: AppIdentity =
        serde_json::from_str(r#"{"name":"Dapp","uri":"https://dapp.example"}"#).unwrap();
    assert_eq!(identity.package, None);
}

#[test]
fn answers_read_as_mwa_bridge_takes_them() {
    let answer = AppAnswer::Authorized {
        accounts: vec![("a2V5".into(), "Main".into())],
        sign_in: None,
    };
    let value: Value = serde_json::from_str(&answer.to_json()).unwrap();
    assert_eq!(value["kind"], "authorized");
    assert_eq!(value["accounts"][0]["publicKey"], "a2V5");
    assert!(value.get("signIn").is_none());
    let value: Value = serde_json::from_str(
        &AppAnswer::NotSubmitted(vec!["c2ln".into(), String::new()]).to_json(),
    )
    .unwrap();
    assert_eq!(value["signatures"][1], "");
}

#[test]
fn a_send_answers_every_signature_or_says_what_went_out() {
    let (one, two) = (b64(&[1; 64]), b64(&[2; 64]));
    assert_eq!(
        sent(&[Ok([1; 64]), Ok([2; 64])]),
        AppAnswer::Sent(vec![one.clone(), two])
    );
    assert_eq!(
        sent(&[Ok([1; 64]), Err(SendError::Failed("no".into()))]),
        AppAnswer::NotSubmitted(vec![one, String::new()])
    );
    assert_eq!(sent(&[]), AppAnswer::Declined);
}

/// One the node has not confirmed went out as far as anyone knows: the app is
/// given its signature to look for, and not told to send it again.
#[test]
fn a_send_that_may_still_land_answers_with_its_signature() {
    let unknown = || {
        Err(SendError::Unknown {
            signature: [2; 64],
            why: "it may still land".into(),
        })
    };
    let failed = || Err(SendError::Failed("no".into()));
    let (one, two) = (b64(&[1; 64]), b64(&[2; 64]));
    assert_eq!(sent(&[unknown()]), AppAnswer::Sent(vec![two.clone()]));
    assert_eq!(
        sent(&[Ok([1; 64]), unknown()]),
        AppAnswer::Sent(vec![one, two.clone()])
    );
    assert_eq!(
        sent(&[unknown(), failed()]),
        AppAnswer::NotSubmitted(vec![two, String::new()])
    );
}

#[test]
fn a_transaction_is_asked_of_the_granted_account_that_signs_it() {
    let other = Pubkey::new_from_array([9; 32]);
    let wire = legacy_transfer(&account());
    let granted = [other, account()];
    assert_eq!(signer_of(&wire, &granted), Some(account()));
    assert_eq!(signer_of(&wire, &[other]), None);
    let params = transactions_params(
        &[other.to_string(), account().to_string()],
        "solana:devnet",
        &[b64(&wire)],
        Some("confirmed"),
    )
    .unwrap();
    assert_eq!(params["transactions"][0]["account"], account().to_string());
    assert_eq!(
        params["transactions"][0]["options"]["commitment"],
        "confirmed"
    );
    assert!(transactions_params(&[], "solana:devnet", &["not base64!".into()], None).is_none());
}

#[tokio::test]
async fn a_new_authorization_is_always_asked_and_shows_who_the_app_says_it_is() {
    let (kit, bridge) = attached();
    let first = authorized(&kit, &bridge, true);
    let AppAnswer::Authorized { accounts, sign_in } = first else {
        panic!("approved: {first:?}");
    };
    assert_eq!(accounts.len(), 1);
    assert_eq!(sign_in, None);

    // Remembered, and still asked: another app can give the same site.
    let session = bridge.app_session(dapp());
    let asking = std::thread::spawn(move || session.answer(AppCall::Authorize { sign_in: None }));
    let id = waiting_id(&kit);
    assert_eq!(
        bridge.app_claim(&id),
        Some(AppClaim {
            name: Some("Dapp".into()),
            package: Some("example.dapp".into()),
        })
    );
    assert!(kit.core.bridge_answer(&id, &BridgeAnswer::Rejected));
    assert_eq!(asking.join().unwrap(), AppAnswer::Declined);
    assert_eq!(bridge.app_claim(&id), None);
}

#[tokio::test]
async fn a_token_goes_on_only_while_its_accounts_are_granted() {
    let (kit, bridge) = attached();
    let session = bridge.app_session(dapp());
    let accounts = vec![account().to_string()];
    assert_eq!(
        session.answer(AppCall::Reauthorize {
            accounts: accounts.clone()
        }),
        AppAnswer::Declined
    );
    assert_eq!(
        session.answer(AppCall::Reauthorize { accounts: vec![] }),
        AppAnswer::Declined
    );
    authorized(&kit, &bridge, true);
    assert_eq!(
        session.answer(AppCall::Reauthorize {
            accounts: accounts.clone()
        }),
        AppAnswer::Reauthorized
    );
    assert_eq!(
        session.answer(AppCall::Reauthorize { accounts: vec![] }),
        AppAnswer::Reauthorized
    );
    let other = vec![Pubkey::new_from_array([9; 32]).to_string()];
    assert_eq!(
        session.answer(AppCall::Reauthorize { accounts: other }),
        AppAnswer::Declined
    );
    kit.core.site_revoke(SITE);
    assert_eq!(
        session.answer(AppCall::Reauthorize { accounts }),
        AppAnswer::Declined
    );
}

#[tokio::test]
async fn a_signature_goes_through_the_queue_and_comes_back_signed() {
    let (kit, bridge) = attached();
    let wire = legacy_transfer(&account());
    let call = AppCall::SignTransactions {
        accounts: vec![account().to_string()],
        chain: "solana:devnet".into(),
        payloads: vec![b64(&wire)],
    };
    // Not connected: turned away without asking.
    assert_eq!(
        bridge.app_session(dapp()).answer(call.clone()),
        AppAnswer::Declined
    );
    assert!(kit.core.slices().bridge.get().is_empty());

    authorized(&kit, &bridge, false);
    let session = bridge.app_session(dapp());
    let asking = std::thread::spawn(move || session.answer(call));
    let id = waiting_id(&kit);
    let mut signed = wire.clone();
    signed[1] = 0xAB;
    assert!(kit
        .core
        .bridge_answer(&id, &BridgeAnswer::Signed(vec![signed.clone()])));
    assert_eq!(
        asking.join().unwrap(),
        AppAnswer::Signed(vec![b64(&signed)])
    );
}

#[tokio::test]
async fn a_closed_session_takes_its_requests_and_its_site_with_it() {
    let (kit, bridge) = attached();
    let session = std::sync::Arc::new(bridge.app_session(dapp()));
    let open = |kit: &Kit| {
        kit.core
            .slices()
            .bridge
            .get()
            .pending()
            .iter()
            .any(|request| request.origin == SITE)
    };
    let asking = {
        let session = session.clone();
        std::thread::spawn(move || session.answer(AppCall::Authorize { sign_in: None }))
    };
    waiting_id(&kit);
    assert!(open(&kit));
    assert!(kit.core.slices().sites.get().connected.is_empty());
    session.close();
    assert_eq!(asking.join().unwrap(), AppAnswer::Declined);
    assert!(!open(&kit));
    assert!(bridge
        .shared
        .apps
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .is_empty());
}

#[tokio::test]
async fn an_app_with_no_site_and_no_package_is_turned_away() {
    let (_kit, bridge) = attached();
    let session = bridge.app_session(AppIdentity::default());
    assert_eq!(session.origin(), None);
    assert_eq!(
        session.answer(AppCall::Authorize { sign_in: None }),
        AppAnswer::Declined
    );
}

/// Every answer an app on the phone gets, byte for byte: `MwaBridge` reads
/// them.
const ANSWERS: &str = r#"
not connected: {"kind":"declined"}
message not connected: {"kind":"declined"}
authorize rejected: {"kind":"declined"}
authorize nothing: {"kind":"declined"}
sign-in: {"accounts":[{"label":"Hot","publicKey":"6kpsY+KcUgq+9VB7Ey7F+ZVHdq6+vnuSQh7qaRRG0iw="}],"kind":"authorized","signIn":{"publicKey":"6kpsY+KcUgq+9VB7Ey7F+ZVHdq6+vnuSQh7qaRRG0iw=","signature":"BQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQ==","signedMessage":"c2lnbiBpbg=="}}
sign-in elsewhere: {"kind":"declined"}
authorize: {"accounts":[{"label":"Main","publicKey":"6kpsY+KcUgq+9VB7Ey7F+ZVHdq6+vnuSQh7qaRRG0iw="}],"kind":"authorized"}
reauthorize: {"kind":"reauthorized"}
sign garbled: {"kind":"invalid","valid":[true,false]}
sign none: {"kind":"declined"}
sign too many: {"kind":"tooMany"}
sign: {"kind":"signed","payloads":["gQE=","gQI="]}
sign rejected: {"kind":"declined"}
send: {"kind":"sent","signatures":["AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQ==","AwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAw=="]}
send failed: {"kind":"notSubmitted","signatures":["AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQ==",""]}
send unknown: {"kind":"sent","signatures":["AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQ==","AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAg=="]}
send too many: {"kind":"tooMany"}
send dropped: {"kind":"declined"}
message: {"kind":"signed","payloads":["aGkEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE"]}
message rejected: {"kind":"declined"}
message garbled: {"kind":"declined"}
two messages: {"kind":"tooMany"}
queue full: {"kind":"tooMany"}
closed: {"kind":"declined"}
closed sign: {"kind":"declined"}
blocked: {"kind":"declined"}
blocked sign: {"kind":"declined"}
deauthorize: {"kind":"done"}"#;

#[tokio::test]
async fn every_answer_to_an_app_is_written_as_it_always_was() {
    use wallet_core::{NewSigner, WalletRecord};
    let (kit, bridge) = attached();
    let core = &kit.core;
    core.create_vault("pw").unwrap();
    let wallet = WalletRecord::from_keypair_seed("Hot", [7; 32]);
    let key = wallet.address().unwrap();
    let signers = vec![NewSigner {
        pubkey: key,
        label: wallet.label.clone(),
        origin: wallet_core::Origin::Imported,
        wallet,
    }];
    core.enroll(
        "add_signers",
        |data| data.add_signers(&signers),
        |book, _| wallet_core::name_signers(book, &signers),
    )
    .unwrap();

    let mut written = String::new();
    let mut add = |case: &str, answer: AppAnswer| {
        written += &format!("\n{case}: {}", answer.to_json());
    };
    let now = |call: AppCall| {
        let answer = bridge.app_session(dapp()).answer(call);
        assert!(core.slices().bridge.get().is_empty());
        answer
    };
    // The answer to `call`, once `decide` did what it does with its id.
    let later = |call: AppCall, decide: &dyn Fn(&str)| {
        let session = bridge.app_session(dapp());
        let asking = std::thread::spawn(move || session.answer(call));
        decide(&waiting_id(&kit));
        asking.join().unwrap()
    };
    let reject = |id: &str| assert!(core.bridge_answer(id, &BridgeAnswer::Rejected));
    let authorize = || AppCall::Authorize { sign_in: None };
    let sign_in = |input: Value| AppCall::Authorize {
        sign_in: Some(input),
    };
    let accounts = || vec![key.to_string()];
    let wire = legacy_transfer(&key);
    let sign = |payloads: Vec<String>| AppCall::SignTransactions {
        accounts: accounts(),
        chain: "solana:devnet".into(),
        payloads,
    };
    let send = |count: usize| AppCall::SignAndSend {
        accounts: accounts(),
        chain: "solana:devnet".into(),
        payloads: vec![b64(&wire); count],
        commitment: None,
        serial: false,
    };
    let message = |payload: &str| AppCall::SignMessages {
        addresses: accounts(),
        payloads: vec![payload.into()],
    };

    add("not connected", now(sign(vec![b64(&wire)])));
    add("message not connected", now(message("aGk=")));
    add("authorize rejected", later(authorize(), &reject));
    let nothing = |id: &str| assert!(core.bridge_connect(id, Vec::new(), false));
    add("authorize nothing", later(authorize(), &nothing));
    let signed_in = |id: &str| {
        assert!(core.bridge_sign_in(id, key, b"sign in".to_vec(), [5; 64], false));
    };
    add("sign-in", later(sign_in(json!({})), &signed_in));
    add(
        "sign-in elsewhere",
        now(sign_in(json!({ "domain": "bank.example" }))),
    );
    let approve = |id: &str| assert!(core.bridge_connect(id, vec![shareable(key)], false));
    add("authorize", later(authorize(), &approve));
    let again = AppCall::Reauthorize {
        accounts: accounts(),
    };
    add("reauthorize", now(again));

    add(
        "sign garbled",
        now(sign(vec![b64(&wire), "not base64!".into()])),
    );
    add("sign none", now(sign(Vec::new())));
    add("sign too many", now(sign(vec![b64(&wire); 17])));
    let signed = |id: &str| {
        let wires = vec![vec![0x81, 1], vec![0x81, 2]];
        assert!(core.bridge_answer(id, &BridgeAnswer::Signed(wires)));
    };
    add("sign", later(sign(vec![b64(&wire); 2]), &signed));
    add("sign rejected", later(sign(vec![b64(&wire)]), &reject));

    let failed = || Err(SendError::Failed("no".into()));
    let unknown = || {
        Err(SendError::Unknown {
            signature: [2; 64],
            why: "perhaps".into(),
        })
    };
    for (case, results) in [
        ("send", vec![Ok([1; 64]), Ok([3; 64])]),
        ("send failed", vec![Ok([1; 64]), failed()]),
        ("send unknown", vec![Ok([1; 64]), unknown()]),
    ] {
        let finish = |id: &str| {
            let sending = core.bridge_begin_send(id, 2).unwrap();
            core.bridge_send_finished(sending, results.clone());
        };
        add(case, later(send(2), &finish));
    }
    add("send too many", now(send(17)));
    let lose = |id: &str| drop(core.bridge_begin_send(id, 1).unwrap());
    add("send dropped", later(send(1), &lose));

    let message_signed = |id: &str| {
        let signed = BridgeAnswer::SignedMessage {
            signed: b"hi".to_vec(),
            signature: [4; 64],
        };
        assert!(core.bridge_answer(id, &signed));
    };
    add("message", later(message("aGk="), &message_signed));
    add("message rejected", later(message("aGk="), &reject));
    add("message garbled", now(message("not base64!")));
    let two = AppCall::SignMessages {
        addresses: accounts(),
        payloads: vec!["aGk=".into(); 2],
    };
    add("two messages", now(two));

    for n in 0..bridge_protocol::MAX_PENDING_PER_ORIGIN {
        let request = BridgeRequest {
            id: format!("w{n}"),
            origin: SITE.into(),
            call: SiteCall::Connect,
        };
        core.public()
            .bridge_push(request, Box::new(|_| {}))
            .unwrap();
    }
    let full = bridge.app_session(dapp()).answer(authorize());
    add("queue full", full);
    for n in 0..bridge_protocol::MAX_PENDING_PER_ORIGIN {
        assert!(core.public().bridge_expire(&format!("w{n}")));
    }

    let closed = bridge.app_session(dapp());
    closed.close();
    add("closed", closed.answer(authorize()));
    add("closed sign", closed.answer(sign(vec![b64(&wire)])));
    core.site_block(SITE);
    add("blocked", now(authorize()));
    add("blocked sign", now(sign(vec![b64(&wire)])));
    core.site_unblock(SITE);
    add("deauthorize", now(AppCall::Deauthorize));

    for (now, then) in written.lines().zip(ANSWERS.lines()) {
        assert_eq!(now, then);
    }
    assert_eq!(written.lines().count(), ANSWERS.lines().count());
}

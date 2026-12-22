//! Every answer a browser gets, byte for byte. An older extension reads what a
//! newer app writes, so a line here changes only with a reason to break it.

use super::*;

const FRAMES: &str = r#"
starting: {"error":{"code":"busy","message":"Airlock is starting."},"id":"1","v":1}
starting, silent: {"id":"2","result":{"accounts":[]},"v":1}
not json: {"error":{"code":"bad_request","message":"The request is not JSON."},"id":"","v":1}
status: {"id":"a","result":{"ready":true,"role":"desktop"},"v":1}
version: {"error":{"code":"bad_request","message":"Unsupported bridge version."},"id":"a","v":1}
late: {"error":{"code":"expired","message":"The request expired."},"id":"a","v":1}
no id: {"id":"","result":{"ready":true,"role":"desktop"},"v":1}
unknown: {"error":{"code":"not_implemented","message":"Airlock does not know this request."},"id":"b","v":1}
show: {"id":"c","result":{},"v":1}
pages: {"id":"d","result":{},"v":1}
cancel: {"id":"c","result":{},"v":1}
disconnect: {"id":"e","result":{},"v":1}
no origin: {"error":{"code":"bad_request","message":"The request does not name the site it comes from."},"id":"f","v":1}
no origin, silent: {"id":"g","result":{"accounts":[]},"v":1}
silent stranger: {"id":"h","result":{"accounts":[]},"v":1}
connect rejected: {"error":{"code":"rejected","message":"Rejected in Airlock."},"id":"i","v":1}
connect: {"id":"j","result":{"accounts":[{"label":"Main","publicKey":"6kpsY+KcUgq+9VB7Ey7F+ZVHdq6+vnuSQh7qaRRG0iw=","signsMessages":true},{"publicKey":"CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk="}]},"v":1}
silent: {"id":"k","result":{"accounts":[{"label":"Hot","publicKey":"6kpsY+KcUgq+9VB7Ey7F+ZVHdq6+vnuSQh7qaRRG0iw=","signsMessages":true}]},"v":1}
sign none: {"error":{"code":"bad_request","message":"No transaction was included."},"id":"l","v":1}
sign too many: {"error":{"code":"not_implemented","message":"Airlock signs at most 16 transactions per request."},"id":"m","v":1}
sign not connected: {"error":{"code":"rejected","message":"This account is not connected to the site."},"id":"n","v":1}
sign not given: {"error":{"code":"rejected","message":"This transaction asks a wallet that is not connected to the site to sign."},"id":"o","v":1}
sign: {"id":"p","result":{"signedTransactions":["gQE=","gQI="]},"v":1}
sign rejected: {"error":{"code":"rejected","message":"Rejected in Airlock."},"id":"q","v":1}
send no network: {"error":{"code":"bad_request","message":"A transaction names no network."},"id":"r","v":1}
send: {"id":"s","result":{"signatures":["AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQ==","AwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAw=="]},"v":1}
send failed: {"error":{"code":"send_failed","message":"The \"node\" said no."},"id":"s","v":1}
send unknown: {"error":{"code":"send_unknown","message":"It may still land.","signature":"AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAg=="},"id":"s","v":1}
send all: {"id":"s","result":{"results":[{"signature":"AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQ=="},{"error":{"code":"send_failed","message":"The \"node\" said no."}},{"error":{"code":"send_unknown","message":"It may still land.","signature":"AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAg=="}}]},"v":1}
send dropped: {"error":{"code":"expired","message":"No decision arrived."},"id":"t","v":1}
message for nobody: {"error":{"code":"rejected","message":"This account is not connected to the site."},"id":"u","v":1}
message not connected: {"error":{"code":"rejected","message":"This account is not connected to the site."},"id":"v","v":1}
message no key: {"error":{"code":"rejected","message":"No key on this device signs as this account."},"id":"w","v":1}
message garbled: {"error":{"code":"rejected","message":"The message was not valid base64."},"id":"x","v":1}
message is a transaction: {"error":{"code":"rejected","message":"These bytes could be read as a Solana transaction, so signing them could move funds."},"id":"y","v":1}
message: {"id":"z","result":{"signature":"BAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBA==","signedMessage":"aGk="},"v":1}
sign-in offchain: {"error":{"code":"rejected","message":"Airlock does not sign in with offchain messages yet."},"id":"A","v":1}
sign-in unreadable: {"error":{"code":"rejected","message":"The sign-in request could not be read."},"id":"B","v":1}
sign-in elsewhere: {"error":{"code":"rejected","message":"The site asked to sign in to bank.example, but it is example.test."},"id":"C","v":1}
sign-in no key: {"error":{"code":"rejected","message":"No key on this device signs as the account this site asked for."},"id":"D","v":1}
sign-in ledger: {"error":{"code":"rejected","message":"A Ledger cannot sign in to a site: it signs messages inside a header that the site would not read as a sign-in. Sign in with another wallet."},"id":"E","v":1}
sign-in: {"id":"F","result":{"account":"E5j2LG0aRXxRumpLXz29L2n8qTIWIY3ImX5Ba9F9k8o=","accounts":[{"label":"Hot","publicKey":"E5j2LG0aRXxRumpLXz29L2n8qTIWIY3ImX5Ba9F9k8o=","signsMessages":true},{"label":"Hot","publicKey":"6kpsY+KcUgq+9VB7Ey7F+ZVHdq6+vnuSQh7qaRRG0iw=","signsMessages":true},{"publicKey":"CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk="}],"signature":"BQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQ==","signedMessage":"c2lnbiBpbg=="},"v":1}
same id: {"error":{"code":"bad_request","message":"A request with this id is already waiting."},"id":"w0","v":1}
queue full: {"error":{"code":"too_many_requests","message":"Too many requests are waiting in Airlock."},"id":"G","v":1}
nobody decided: {"error":{"code":"expired","message":"No decision arrived."},"id":"w0","v":1}
blocked connect: {"error":{"code":"rejected","message":"This site is blocked in Airlock."},"id":"H","v":1}
blocked silent: {"id":"I","result":{"accounts":[]},"v":1}
blocked sign: {"error":{"code":"rejected","message":"This site is blocked in Airlock."},"id":"J","v":1}
blocked message: {"error":{"code":"rejected","message":"This site is blocked in Airlock."},"id":"K","v":1}
blocked sign-in: {"error":{"code":"rejected","message":"This site is blocked in Airlock."},"id":"L","v":1}
told: {"method":"accountsChanged","origin":"https://a.test","params":{"accounts":[{"publicKey":"AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI="},{"publicKey":"AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE="}]},"v":1}
told: {"method":"accountsChanged","origin":"https://b.test","params":{"accounts":[]},"v":1}"#;

/// The frames written so far, one `case: frame` a line.
#[derive(Default)]
struct Written(String);

impl Written {
    fn add(&mut self, case: &str, frame: &[u8]) {
        let frame = std::str::from_utf8(frame).unwrap();
        self.0 += &format!("\n{case}: {frame}");
    }

    /// The answer to `request`, which nobody has to decide.
    fn now(&mut self, case: &str, peer: &Peer, request: Value) {
        let answer = sent(peer, request);
        assert!(matches!(answer, Answer::Now(_)), "{case}");
        self.add(case, &settled(answer));
    }

    /// The answer to `request`, once `decide` did.
    fn later(&mut self, case: &str, peer: &Peer, request: Value, decide: impl FnOnce()) {
        let answer = sent(peer, request);
        assert!(matches!(answer, Answer::Later(_)), "{case}");
        decide();
        self.add(case, &settled(answer));
    }
}

fn request(id: &str, method: &str, params: Value) -> Value {
    json!({ "v": 1, "id": id, "origin": ORIGIN, "method": method, "params": params })
}

/// `method` for `count` transactions of `account`.
fn for_transactions(id: &str, method: &str, account: Pubkey, count: usize) -> Value {
    let one = json!({
        "account": account.to_string(),
        "transaction": v1_b64(&paid_by(&account, &account)),
        "chain": "solana:devnet",
    });
    request(id, method, json!({ "transactions": vec![one; count] }))
}

#[tokio::test]
async fn every_answer_to_a_browser_is_written_as_it_always_was() {
    let mut written = Written::default();

    // Before the window opened the core.
    let starting = Peer::new(Bridge::new(), None);
    let silent = |id| request(id, "connect", json!({ "silent": true }));
    written.now("starting", &starting, connect_from("1", ORIGIN));
    written.now("starting, silent", &starting, silent("2"));

    let (kit, bridge) = attached_bridge();
    let core = &kit.core;
    let peer = Peer::new(bridge.clone(), None);
    let wallets = with_hot_wallets(&kit, &[7, 8]);
    let (given, other) = (wallets[0], wallets[1]);
    let ledger = Pubkey::new_from_array([42; 32]);
    let record = wallet_core::WalletRecord::hardware(
        "Ledger",
        wallet_core::HardwareVendor::Ledger,
        ledger,
        "m/44'/501'/0'/0'",
    );
    core.enroll(
        "add_hardware_wallets",
        |data| data.add_hardware_wallets(std::slice::from_ref(&record)),
        |book, _| wallet_core::name_offline_wallet(book, ledger, "Ledger"),
    )
    .unwrap();

    // Read before anyone is asked.
    written.add("not json", &settled(peer.answer(b"{")));
    let status = json!({ "v": 1, "id": "a", "method": "status" });
    written.now("status", &peer, status.clone());
    let mut version = status.clone();
    version["v"] = json!(2);
    written.now("version", &peer, version);
    let mut late = status.clone();
    late["expiresAt"] = json!(1);
    written.now("late", &peer, late);
    let mut nameless = status.clone();
    nameless.as_object_mut().unwrap().remove("id");
    written.now("no id", &peer, nameless);
    written.now("unknown", &peer, request("b", "mint", json!({})));
    written.now(
        "show",
        &peer,
        json!({ "v": 1, "id": "c", "method": "show" }),
    );
    let pages = json!({ "v": 1, "id": "d", "method": "pages", "params": { "origins": [ORIGIN] } });
    written.now("pages", &peer, pages);
    written.now("cancel", &peer, cancel_of("none"));
    written.now("disconnect", &peer, request("e", "disconnect", json!({})));
    written.now("no origin", &peer, connect_from("f", "null"));
    let mut elsewhere = silent("g");
    elsewhere["origin"] = json!("null");
    written.now("no origin, silent", &peer, elsewhere);

    // Connect.
    written.now("silent stranger", &peer, silent("h"));
    written.later("connect rejected", &peer, connect_from("i", ORIGIN), || {
        assert!(core.bridge_answer("i", &BridgeAnswer::Rejected));
    });
    written.later("connect", &peer, connect_from("j", ORIGIN), || {
        let vault = wallet_core::ShareableAccount {
            contract: true,
            label: String::new(),
            ..shareable(Pubkey::new_from_array([9; 32]))
        };
        let accounts = vec![shareable(given), vault];
        assert!(core.bridge_connect("j", accounts, false));
    });
    written.now("silent", &peer, silent("k"));

    // Transactions.
    let sign = "signTransaction";
    let ask_sign = |id, account, count| for_transactions(id, sign, account, count);
    written.now("sign none", &peer, ask_sign("l", given, 0));
    let over = MAX_TRANSACTIONS + 1;
    written.now("sign too many", &peer, ask_sign("m", given, over));
    written.now("sign not connected", &peer, ask_sign("n", other, 1));
    let foreign = asking("o", given, &[paid_by(&other, &other)]);
    written.now("sign not given", &peer, foreign);
    written.later("sign", &peer, ask_sign("p", given, 2), || {
        let wires = vec![vec![0x81, 1], vec![0x81, 2]];
        assert!(core.bridge_answer("p", &BridgeAnswer::Signed(wires)));
    });
    written.later("sign rejected", &peer, ask_sign("q", given, 1), || {
        assert!(core.bridge_answer("q", &BridgeAnswer::Rejected));
    });
    let mut unnamed = for_transactions("r", SEND, given, 1);
    let one = &mut unnamed["params"]["transactions"][0];
    one.as_object_mut().unwrap().remove("chain");
    written.now("send no network", &peer, unnamed);

    let failed = || Err(SendError::Failed("The \"node\" said no.".into()));
    let unknown = || {
        Err(SendError::Unknown {
            signature: [2; 64],
            why: "It may still land.".into(),
        })
    };
    for (method, case, results) in [
        (SEND, "send", vec![Ok([1; 64]), Ok([3; 64])]),
        (SEND, "send failed", vec![Ok([1; 64]), failed()]),
        (SEND, "send unknown", vec![failed(), unknown()]),
        (SEND_ALL, "send all", vec![Ok([1; 64]), failed(), unknown()]),
    ] {
        let count = results.len();
        let ask = for_transactions("s", method, given, count);
        written.later(case, &peer, ask, || {
            let sending = core.bridge_begin_send("s", count).unwrap();
            core.bridge_send_finished(sending, results);
        });
    }
    let dropped = for_transactions("t", SEND, given, 1);
    written.later("send dropped", &peer, dropped, || {
        drop(core.bridge_begin_send("t", 1).unwrap());
    });

    // Messages.
    let nobody = request("u", "signMessage", json!({ "message": "aGk=" }));
    written.now("message for nobody", &peer, nobody);
    let stranger = sign_message("v", other, b"hi");
    written.now("message not connected", &peer, stranger);
    let keyless = sign_message("w", Pubkey::new_from_array([9; 32]), b"hi");
    written.now("message no key", &peer, keyless);
    let mut garbled = sign_message("x", given, b"hi");
    garbled["params"]["message"] = json!("not base64!");
    written.now("message garbled", &peer, garbled);
    let transaction = sign_message("y", given, &paid_by(&given, &given));
    written.now("message is a transaction", &peer, transaction);
    written.later("message", &peer, sign_message("z", given, b"hi"), || {
        let signed = BridgeAnswer::SignedMessage {
            signed: b"hi".to_vec(),
            signature: [4; 64],
        };
        assert!(core.bridge_answer("z", &signed));
    });

    // Sign-in.
    let offchain = json!({ "useOffchainMessage": {} });
    written.now("sign-in offchain", &peer, sign_in_ask("A", offchain));
    let odd = json!({ "domain": 7 });
    written.now("sign-in unreadable", &peer, sign_in_ask("B", odd));
    let bank = json!({ "domain": "bank.example" });
    written.now("sign-in elsewhere", &peer, sign_in_ask("C", bank));
    let theirs = json!({ "address": account().to_string() });
    written.now("sign-in no key", &peer, sign_in_ask("D", theirs));
    let device = json!({ "address": ledger.to_string() });
    written.now("sign-in ledger", &peer, sign_in_ask("E", device));
    written.later("sign-in", &peer, sign_in_ask("F", json!({})), || {
        let signed = b"sign in".to_vec();
        assert!(core.bridge_sign_in("F", other, signed, [5; 64], false));
    });

    // The queue.
    let first = sent(&peer, connect_from("w0", "https://full.test"));
    let again = connect_from("w0", "https://other.test");
    written.now("same id", &peer, again);
    for n in 1..bridge_protocol::MAX_PENDING_PER_ORIGIN {
        sent(&peer, connect_from(&format!("w{n}"), "https://full.test"));
    }
    let full = connect_from("G", "https://full.test");
    written.now("queue full", &peer, full);
    peer.closed();
    written.add("nobody decided", &settled(first));

    // Blocked.
    core.site_block(ORIGIN);
    written.now("blocked connect", &peer, connect_from("H", ORIGIN));
    written.now("blocked silent", &peer, silent("I"));
    written.now("blocked sign", &peer, ask_sign("J", given, 1));
    let message = sign_message("K", given, b"hi");
    written.now("blocked message", &peer, message);
    written.now("blocked sign-in", &peer, sign_in_ask("L", json!({})));

    // Not an answer: what a site is told when what it holds changes.
    let public = core.public();
    let before = held(&[("https://a.test", &[1]), ("https://b.test", &[3])]);
    let after = held(&[("https://a.test", &[2, 1])]);
    for frame in changes(&before, &after, &public) {
        written.add("told", &frame);
    }

    for (now, then) in written.0.lines().zip(FRAMES.lines()) {
        assert_eq!(now, then);
    }
    assert_eq!(written.0.lines().count(), FRAMES.lines().count());
}

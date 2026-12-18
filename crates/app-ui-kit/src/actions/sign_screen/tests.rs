//! What a task that takes time does when the screen has moved on: the real form
//! and the real actions, on a node whose answers a test holds back.

use super::*;
use crate::state::forms::{SignForm, Submission};
use crate::state::session::OnlineHooks;
use crate::state::submit::{SiteSendFut, SubmitFut, SubmitHandle, TxSubmit};
use crate::state::use_session;
use app_core::bridge::{BridgeRequest, SiteCall, SiteTransaction, SiteWire};
use app_core::testing::{kit, Kit};
use app_core::{Core, FlowId};
use dioxus::dioxus_core::{NoOpMutations, ScopeId, VirtualDom};
use serde_json::Value;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::{mpsc, Arc};
use std::time::Duration;
use wallet_core::simulate::SimulationReply;
use wallet_core::{apply_local_signatures, compile_v1, Cluster, SolanaRpc};
use wallet_flows::testing::{legacy_transfer, pk, transfer_instruction, FakeRpc, Gate};

#[derive(Clone)]
struct Held {
    core: Core,
    rpc: Arc<FakeRpc>,
    submit: SubmitHandle,
    session: Rc<Cell<Option<Session>>>,
    pane: Rc<Cell<PaneState>>,
}

/// Whether the pane is open, and its scope.
type PaneState = Option<(Signal<bool>, Option<ScopeId>)>;

/// The Sign screen's own scope, which goes when another pane is opened.
#[component]
fn Pane() -> Element {
    let state = use_context::<Rc<Cell<PaneState>>>();
    use_hook(|| {
        if let Some((open, _)) = state.get() {
            state.set(Some((open, Some(dioxus::core::current_scope_id()))));
        }
    });
    rsx! {}
}

fn app(held: Held) -> Element {
    let core = use_hook(|| CopyValue::new(held.core.clone()));
    let rpc = held.rpc.clone();
    let hooks = OnlineHooks::new(
        move || Ok(rpc.clone() as Arc<dyn SolanaRpc>),
        || {},
        || {},
        || Box::pin(async { Ok(String::new()) }),
    );
    let session = use_session(core, hooks, held.submit.clone());
    held.session.set(Some(session));
    let open = use_signal(|| true);
    use_hook(|| {
        held.pane.set(Some((open, None)));
        provide_context(held.pane.clone());
    });
    rsx! {
        if open() {
            Pane {}
        }
    }
}

/// A running window, with a vault that holds one hot key.
struct Screen {
    kit: Kit,
    dom: VirtualDom,
    session: Session,
    rpc: Arc<FakeRpc>,
    key: Pubkey,
    pane: Rc<Cell<PaneState>>,
}

const SEED: [u8; 32] = [7; 32];

/// A node that answers a simulation as a transaction that would succeed.
fn good_node() -> FakeRpc {
    FakeRpc {
        simulation: Some(SimulationReply {
            err: None,
            logs: Vec::new(),
            units_consumed: Some(1000),
            loaded_accounts_data_size: Some(1000),
            balances: Vec::new(),
            inner: Vec::new(),
            return_data: None,
        }),
        ..FakeRpc::default()
    }
}

impl Screen {
    async fn new() -> Self {
        Self::on(good_node(), SubmitHandle::none()).await
    }

    async fn submitting(submit: SubmitHandle) -> Self {
        Self::on(good_node(), submit).await
    }

    async fn on(rpc: FakeRpc, submit: SubmitHandle) -> Self {
        let kit = kit();
        kit.core.create_vault("pw").unwrap();
        let wallet = wallet_core::WalletRecord::from_keypair_seed("Hot", SEED);
        let key = wallet.address().unwrap();
        let signers = vec![wallet_core::NewSigner {
            pubkey: key,
            label: wallet.label.clone(),
            origin: wallet_core::Origin::Imported,
            wallet,
        }];
        kit.core
            .enroll(
                "add_signers",
                |data| data.add_signers(&signers),
                |book, _| wallet_core::name_signers(book, &signers),
            )
            .unwrap();
        let rpc = Arc::new(rpc);
        let session = Rc::new(Cell::new(None));
        let pane = Rc::new(Cell::new(None));
        let mut dom = VirtualDom::new_with_props(
            app,
            Held {
                core: kit.core.clone(),
                rpc: rpc.clone(),
                submit,
                session: session.clone(),
                pane: pane.clone(),
            },
        );
        dom.rebuild_in_place();
        let session = session.get().unwrap();
        let mut screen = Self {
            kit,
            dom,
            session,
            rpc,
            key,
            pane,
        };
        screen.settle().await;
        screen
    }

    fn form(&self) -> SignForm {
        self.session.forms.sign
    }

    /// Run `then` as the window would, in its scope.
    fn act<R>(&self, then: impl FnOnce() -> R) -> R {
        self.dom.in_scope(ScopeId::ROOT, then)
    }

    /// Run `then` as a button of the Sign screen would, in the pane's scope.
    fn in_pane<R>(&self, then: impl FnOnce() -> R) -> R {
        let (_, scope) = self.pane.get().unwrap();
        self.dom.in_scope(scope.unwrap(), then)
    }

    /// Go to another pane.
    async fn close_pane(&mut self) {
        let (mut open, _) = self.pane.get().unwrap();
        self.act(|| open.set(false));
        self.dom.render_immediate(&mut NoOpMutations);
        self.settle().await;
    }

    /// Let what is under way go as far as it can.
    async fn settle(&mut self) {
        for _ in 0..4 {
            let _ = tokio::time::timeout(Duration::from_millis(40), self.dom.wait_for_work()).await;
            self.dom.render_immediate(&mut NoOpMutations);
        }
    }

    fn wire(&self) -> Option<Vec<u8>> {
        self.act(|| self.form().wire.peek().clone())
    }

    fn load(&self, wire: &[u8], from: TxSource) {
        self.act(|| self.form().load(SignLoad::new(wire.to_vec(), from)));
    }

    /// A transaction this window's key can sign, different for each `to`.
    fn transfer(&self, to: u8) -> Vec<u8> {
        compile_v1(
            self.key,
            vec![transfer_instruction(self.key, pk(to))],
            None,
            Some(solana_hash::Hash::new_from_array([3; 32])),
        )
        .unwrap()
        .wire
    }

    /// A busy flag, as a button of the screen has.
    fn busy(&self) -> Signal<bool> {
        self.act(|| Signal::new(false))
    }

    /// A site's request waiting in the core, and where its reply goes.
    fn request(&self, id: &str, origin: &str, wire: &[u8]) -> mpsc::Receiver<Vec<u8>> {
        let (send, reply) = mpsc::channel();
        let answers = id.to_owned();
        self.kit
            .core
            .public()
            .bridge_push(
                BridgeRequest {
                    id: id.into(),
                    origin: origin.into(),
                    call: SiteCall::SignTransactions(vec![SiteTransaction {
                        account: self.key,
                        wire: SiteWire::Readable(TxFormat::V1, wire.to_vec()),
                        chain: None,
                        commitment: None,
                    }]),
                },
                Box::new(move |reply| {
                    let _ = send.send(reply.encode(&answers));
                }),
            )
            .unwrap();
        reply
    }
}

fn browser(id: &str, origin: &str) -> TxSource {
    TxSource::Browser {
        id: id.into(),
        origin: origin.into(),
    }
}

fn is_signed(wire: &[u8]) -> bool {
    let view = parse_wire(wire).unwrap();
    (0..view.num_required_signatures).all(|slot| view.slot_valid(slot))
}

fn signed_by_seed(wire: &[u8]) -> Vec<u8> {
    let key = KeypairSigner::from_seed(&SEED).unwrap();
    let signers: [&dyn WalletSigner; 1] = [&key];
    apply_local_signatures(wire, &signers).unwrap()
}

// ---- A site's request that something else takes the screen from.

const SITE: &str = "https://site.example";

#[tokio::test]
async fn a_sites_request_replaced_by_the_apps_own_comes_back_with_its_signature() {
    let mut screen = Screen::new().await;
    let asked = screen.transfer(1);
    let _reply = screen.request("aside-1", SITE, &asked);
    screen.settle().await;
    let signed = signed_by_seed(&asked);
    screen.load(&signed, browser("aside-1", SITE));

    let own = screen.transfer(2);
    screen.act(|| {
        screen
            .session
            .open_in_sign(SignLoad::new(own.clone(), TxSource::Wallets))
    });
    assert_eq!(screen.wire(), Some(own));
    assert_eq!(
        screen.act(|| screen.form().displaced.peek().clone()),
        Some(("aside-1".to_string(), SITE.to_string()))
    );

    // The request modal prepares it again from what the site sent.
    screen.act(|| {
        screen
            .session
            .open_in_sign(SignLoad::new(asked.clone(), browser("aside-1", SITE)))
    });
    assert_eq!(screen.wire(), Some(signed));
    assert_eq!(
        screen.act(|| screen.form().source.peek().clone()),
        Some(browser("aside-1", SITE))
    );
    assert_eq!(screen.act(|| screen.form().displaced.peek().clone()), None);
    assert!(screen.act(|| screen.form().set_aside.peek().is_empty()));
}

#[tokio::test]
async fn a_request_that_left_the_queue_is_not_kept() {
    let mut screen = Screen::new().await;
    let asked = screen.transfer(1);
    let _reply = screen.request("aside-2", SITE, &asked);
    screen.settle().await;
    screen.load(&signed_by_seed(&asked), browser("aside-2", SITE));
    let own = screen.transfer(2);
    screen.act(|| {
        screen
            .session
            .open_in_sign(SignLoad::new(own, TxSource::Build { template: None }))
    });

    screen.act(|| {
        screen
            .session
            .bridge_answer("aside-2", BridgeAnswer::Rejected)
    });
    screen.settle().await;
    let other = screen.transfer(3);
    let _other_reply = screen.request("aside-3", SITE, &other);
    screen.settle().await;
    screen.act(|| {
        screen
            .session
            .open_in_sign(SignLoad::new(other.clone(), browser("aside-3", SITE)))
    });
    assert_eq!(screen.wire(), Some(other));
    assert!(screen.act(|| screen.form().set_aside.peek().is_empty()));
    assert_eq!(screen.act(|| screen.form().displaced.peek().clone()), None);
}

#[tokio::test]
async fn only_a_signed_transaction_of_the_apps_own_would_be_lost() {
    let screen = Screen::new().await;
    let own = screen.transfer(1);
    screen.load(&own, TxSource::Wallets);
    assert!(!screen.act(|| screen.form().holds_signed_work()));
    screen.load(&signed_by_seed(&own), TxSource::Pasted);
    assert!(screen.act(|| screen.form().holds_signed_work()));
    // A site's request is set aside instead.
    screen.load(&signed_by_seed(&own), browser("aside-4", SITE));
    assert!(!screen.act(|| screen.form().holds_signed_work()));
}

// ---- The keys a press of Sign builds.

#[tokio::test]
async fn a_press_of_sign_builds_only_the_keys_the_transaction_asks_for() {
    let screen = Screen::new().await;
    let other = wallet_core::WalletRecord::from_keypair_seed("Other", [8; 32]);
    let other_key = other.address().unwrap();
    let signers = vec![wallet_core::NewSigner {
        pubkey: other_key,
        label: other.label.clone(),
        origin: wallet_core::Origin::Imported,
        wallet: other,
    }];
    screen
        .kit
        .core
        .enroll(
            "add_signers",
            |data| data.add_signers(&signers),
            |book, _| wallet_core::name_signers(book, &signers),
        )
        .unwrap();

    let built = |wire: &[u8]| {
        screen.act(|| {
            screen
                .session
                .local_signers_for(wire)
                .iter()
                .map(WalletSigner::pubkey)
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(built(&screen.transfer(1)), [screen.key]);
    // A key it does not name, however many it would take to find out.
    let elsewhere = compile_v1(
        pk(50),
        vec![transfer_instruction(pk(50), pk(1))],
        None,
        Some(solana_hash::Hash::new_from_array([3; 32])),
    )
    .unwrap();
    assert!(built(&elsewhere.wire).is_empty());
    assert!(built(b"not a transaction").is_empty());
}

// ---- What is stored behind an approval.

fn some_target() -> wallet_core::StoredTarget {
    let squad = wallet_core::squads::Squad::v4(&pk(50));
    wallet_core::StoredTarget {
        squad,
        proposal: squad.proposal(1),
        transaction: None,
    }
}

#[tokio::test]
async fn a_late_answer_about_what_is_stored_stays_off_what_took_its_place() {
    let mut screen = Screen::new().await;
    screen.load(&screen.transfer(1), TxSource::Pasted);
    screen.settle().await;
    let reading = screen.act(|| Signal::new(false));

    screen.rpc.gate.hold();
    screen.act(|| read_stored_behind(screen.session, vec![some_target()], reading));
    screen.settle().await;
    assert!(screen.act(|| *reading.peek()));

    screen.load(&screen.transfer(2), TxSource::Pasted);
    screen.rpc.gate.open();
    screen.settle().await;
    // Not an answer for this one, and free to ask about it.
    assert!(!screen.act(|| *reading.peek()));
    assert_eq!(
        screen.act(|| screen.form().stored_behind.peek().clone()),
        None
    );
}

#[tokio::test]
async fn a_node_that_cannot_be_asked_has_said_nothing_and_is_not_asked_again() {
    let down = FakeRpc {
        offline: true,
        ..good_node()
    };
    let mut screen = Screen::on(down, SubmitHandle::none()).await;
    screen.load(&screen.transfer(1), TxSource::Pasted);
    screen.settle().await;
    let reading = screen.act(|| Signal::new(false));

    screen.act(|| read_stored_behind(screen.session, vec![some_target()], reading));
    screen.settle().await;
    assert!(!screen.act(|| *reading.peek()));
    assert_eq!(
        screen.act(|| screen.form().stored_behind.peek().clone()),
        Some(Default::default())
    );
}

#[tokio::test]
async fn what_was_checked_or_read_goes_with_the_transaction_and_a_new_note_unsays_it() {
    let mut screen = Screen::new().await;
    let wire = screen.transfer(1);
    screen.load(&wire, TxSource::Pasted);
    screen.settle().await;
    let form = screen.form();
    let tx = decode_on_sign(&wire, &wallet_core::LookupTables::new()).unwrap();
    let mark = || {
        screen.act(|| {
            let (mut checked, mut behind) = (form.blind_checked, form.stored_behind);
            checked.set(Some(wallet_core::sha256_bytes(&tx.message)));
            behind.set(Some(Default::default()));
        })
    };

    // A note for this message may say something else of what was checked.
    mark();
    let store = wallet_core::IdlStore::open(
        wallet_vault::store::MemoryStore::new(),
        wallet_core::MemoryBodies::new(),
    );
    let note = wallet_core::context_note(&store, &tx).unwrap();
    screen.act(|| attach_context(screen.session, note));
    assert_eq!(screen.act(|| *form.blind_checked.peek()), None);

    // One for some other message changes nothing.
    mark();
    let other = decode_on_sign(&screen.transfer(2), &wallet_core::LookupTables::new()).unwrap();
    let elsewhere = wallet_core::context_note(&store, &other).unwrap();
    screen.act(|| attach_context(screen.session, elsewhere));
    assert!(screen.act(|| form.blind_checked.peek().is_some()));

    // Another transaction starts over.
    screen.load(&screen.transfer(3), TxSource::Pasted);
    assert_eq!(screen.act(|| *form.blind_checked.peek()), None);
    assert_eq!(screen.act(|| form.stored_behind.peek().clone()), None);
}

// ---- A simulation.

#[tokio::test]
async fn a_simulation_fits_the_limits_of_the_transaction_it_asked_about() {
    let mut screen = Screen::new().await;
    let wire = screen.transfer(1);
    screen.load(&wire, TxSource::Pasted);
    let tx = decode_v1_transaction(&wire).unwrap();

    screen.act(|| start_simulation(screen.session, tx));
    screen.settle().await;

    let fitted = screen.wire().unwrap();
    assert_ne!(fitted, wire);
    let form = screen.form();
    screen.act(|| {
        assert!(matches!(*form.simulation.peek(), SimState::Done(_)));
        // It came from outside, so it says what changed in it.
        assert!(form
            .note
            .peek()
            .as_ref()
            .unwrap()
            .plain()
            .contains("compute limits"));
        let fitted = decode_v1_transaction(&fitted).unwrap();
        assert_eq!(
            *form.simulated_for.peek(),
            Some(form.simulation_key(&fitted.message))
        );
    });
}

#[tokio::test]
async fn a_late_simulation_does_not_replace_the_transaction_that_took_its_place() {
    let mut screen = Screen::new().await;
    let (asked, next) = (screen.transfer(1), screen.transfer(2));
    screen.load(&asked, TxSource::Pasted);
    let tx = decode_v1_transaction(&asked).unwrap();

    screen.rpc.gate.hold();
    screen.act(|| start_simulation(screen.session, tx));
    screen.settle().await;
    screen.load(&next, browser("b", "https://b.test"));
    screen.rpc.gate.open();
    screen.settle().await;

    assert_eq!(screen.wire().unwrap(), next);
    let form = screen.form();
    screen.act(|| {
        assert!(matches!(*form.simulation.peek(), SimState::Idle));
        assert_eq!(*form.source.peek(), Some(browser("b", "https://b.test")));
    });
}

#[tokio::test]
async fn a_late_simulation_does_not_take_a_signature_off_the_transaction() {
    let mut screen = Screen::new().await;
    let wire = screen.transfer(1);
    screen.load(&wire, TxSource::Pasted);
    let tx = decode_v1_transaction(&wire).unwrap();

    screen.rpc.gate.hold();
    screen.act(|| start_simulation(screen.session, tx));
    screen.settle().await;
    // Signed while the node was answering: a fit would void the signature.
    let signed = signed_by_seed(&wire);
    let mut stored = screen.form().wire;
    screen.act(|| stored.set(Some(signed.clone())));
    screen.rpc.gate.open();
    screen.settle().await;

    assert_eq!(screen.wire().unwrap(), signed);
    assert!(is_signed(&signed));
}

#[tokio::test]
async fn fitting_what_this_app_made_says_nothing() {
    let mut screen = Screen::new().await;
    let wire = screen.transfer(1);
    screen.load(&wire, TxSource::Build { template: None });
    let tx = decode_v1_transaction(&wire).unwrap();
    screen.act(|| start_simulation(screen.session, tx));
    screen.settle().await;

    assert_ne!(screen.wire().unwrap(), wire);
    let form = screen.form();
    screen.act(|| assert!(form.note.peek().is_none()));
}

// ---- A signature.

#[tokio::test]
async fn a_signature_goes_to_the_request_it_was_made_for() {
    let mut screen = Screen::new().await;
    let wire = screen.transfer(1);
    let reply = screen.request("a", "https://a.test", &wire);
    screen.settle().await;
    screen.load(&wire, browser("a", "https://a.test"));

    let busy = screen.busy();
    screen.act(|| sign_loaded(screen.session, busy, BlockhashOnSign::Keep));
    screen.settle().await;

    let answer: Value = serde_json::from_slice(&reply.try_recv().unwrap()).unwrap();
    assert_eq!(answer["id"], "a");
    assert!(answer["result"]["signedTransactions"].is_array());
    assert!(is_signed(&screen.wire().unwrap()));
    screen.act(|| assert!(!*busy.peek()));
}

#[tokio::test]
async fn a_signature_never_reaches_a_request_that_replaced_its_own_on_screen() {
    let mut screen = Screen::new().await;
    let (for_a, for_b) = (screen.transfer(1), screen.transfer(2));
    let reply_a = screen.request("a", "https://a.test", &for_a);
    let reply_b = screen.request("b", "https://b.test", &for_b);
    screen.settle().await;
    screen.load(&for_a, browser("a", "https://a.test"));

    screen.rpc.gate.hold();
    let busy = screen.busy();
    screen.act(|| sign_loaded(screen.session, busy, BlockhashOnSign::Fresh));
    screen.settle().await;
    // Site B's request comes up on Review while A's signature is being made.
    screen.load(&for_b, browser("b", "https://b.test"));
    screen.rpc.gate.open();
    screen.settle().await;

    assert!(
        reply_b.try_recv().is_err(),
        "site B got a transaction signed for site A"
    );
    assert!(reply_a.try_recv().is_err());
    assert_eq!(screen.wire().unwrap(), for_b);
    assert_eq!(screen.kit.core.slices().bridge.get().len(), 2);
    screen.act(|| assert!(!*busy.peek()));
}

#[tokio::test]
async fn a_signature_finished_after_the_screen_cleared_stays_off_it() {
    let mut screen = Screen::new().await;
    let wire = screen.transfer(1);
    screen.load(&wire, TxSource::Pasted);

    screen.rpc.gate.hold();
    let busy = screen.busy();
    screen.act(|| sign_loaded(screen.session, busy, BlockhashOnSign::Fresh));
    screen.settle().await;
    let form = screen.form();
    screen.act(|| form.clear());
    screen.rpc.gate.open();
    screen.settle().await;

    assert_eq!(screen.wire(), None);
    screen.act(|| assert_eq!(*form.error.peek(), None));
}

#[tokio::test]
async fn a_press_that_waited_for_the_vault_signs_nothing_if_the_screen_moved_on() {
    let mut screen = Screen::new().await;
    let (pressed, next) = (screen.transfer(1), screen.transfer(2));
    screen.load(&pressed, TxSource::Pasted);
    screen.kit.core.lock();
    screen.settle().await;

    let busy = screen.busy();
    screen.act(|| sign_loaded(screen.session, busy, BlockhashOnSign::Keep));
    screen.load(&next, TxSource::Pasted);
    screen.kit.core.unlock("pw").unwrap();
    screen.settle().await;
    screen.act(|| screen.session.unlock_prompt_done());
    screen.settle().await;

    assert_eq!(
        screen.wire().unwrap(),
        next,
        "signed something nobody pressed Sign on"
    );
}

#[tokio::test]
async fn a_press_that_waited_for_the_vault_signs_what_it_was_for() {
    let mut screen = Screen::new().await;
    let wire = screen.transfer(1);
    screen.load(&wire, TxSource::Pasted);
    screen.kit.core.lock();
    screen.settle().await;

    let busy = screen.busy();
    screen.act(|| sign_loaded(screen.session, busy, BlockhashOnSign::Keep));
    screen.kit.core.unlock("pw").unwrap();
    screen.settle().await;
    screen.act(|| screen.session.unlock_prompt_done());
    screen.settle().await;

    assert!(is_signed(&screen.wire().unwrap()));
}

#[tokio::test]
async fn a_failed_signature_for_what_left_the_screen_says_nothing_on_it() {
    // A node that fails: a press on an expired blockhash can sign nothing.
    let down = FakeRpc {
        offline: true,
        ..good_node()
    };
    let mut screen = Screen::on(down, SubmitHandle::none()).await;
    let (pressed, next) = (screen.transfer(1), screen.transfer(2));
    screen.load(&pressed, TxSource::Pasted);
    screen.rpc.gate.hold();
    let busy = screen.busy();
    screen.act(|| sign_loaded(screen.session, busy, BlockhashOnSign::Required));
    screen.settle().await;
    screen.load(&next, TxSource::Pasted);
    screen.rpc.gate.open();
    screen.settle().await;

    let form = screen.form();
    screen.act(|| {
        assert_eq!(*form.error.peek(), None);
        assert!(!*busy.peek());
    });
    assert_eq!(screen.wire().unwrap(), next);
}

#[tokio::test]
async fn a_failed_signature_for_what_is_on_screen_says_why() {
    let down = FakeRpc {
        offline: true,
        ..good_node()
    };
    let mut screen = Screen::on(down, SubmitHandle::none()).await;
    let wire = screen.transfer(1);
    screen.load(&wire, TxSource::Pasted);
    let busy = screen.busy();
    screen.act(|| sign_loaded(screen.session, busy, BlockhashOnSign::Required));
    screen.settle().await;

    let form = screen.form();
    screen.act(|| assert!(form.error.peek().is_some()));
    assert_eq!(screen.wire().unwrap(), wire);
}

// ---- A blockhash.

#[tokio::test]
async fn a_late_blockhash_leaves_alone_the_transaction_that_took_its_place() {
    let mut screen = Screen::new().await;
    let (old, next) = (screen.transfer(1), screen.transfer(2));
    screen.load(&old, TxSource::Pasted);

    screen.rpc.gate.hold();
    let busy = screen.busy();
    screen.act(|| refresh_loaded(screen.session, busy));
    screen.settle().await;
    screen.load(&next, TxSource::Pasted);
    screen.rpc.gate.open();
    screen.settle().await;

    assert_eq!(screen.wire().unwrap(), next);
    let form = screen.form();
    screen.act(|| {
        // Its clock is its own: the height of the other blockhash is not on it.
        assert_eq!(*form.clock.expiry.peek(), None);
        assert_eq!(*form.note.peek(), None);
        assert!(!*busy.peek());
    });
}

#[tokio::test]
async fn a_new_blockhash_lands_with_its_expiry_when_nothing_else_happened() {
    let mut screen = Screen::new().await;
    let wire = screen.transfer(1);
    screen.load(&wire, TxSource::Pasted);
    let busy = screen.busy();
    screen.act(|| refresh_loaded(screen.session, busy));
    screen.settle().await;

    assert_ne!(screen.wire().unwrap(), wire);
    let form = screen.form();
    screen.act(|| {
        assert_eq!(*form.clock.expiry.peek(), Some(BlockhashExpiry::exact(150)));
        assert!(form.note.peek().is_some());
    });
}

/// A transaction that creates an account comes signed by the new account's
/// key, which is gone. Moved to a fresh blockhash, that signature is void,
/// and a key made here takes the new account's place, so this device can
/// sign the whole of it again.
#[tokio::test]
async fn a_creation_on_a_new_blockhash_gets_a_one_time_key_made_here() {
    let mut screen = Screen::new().await;
    let new_account = wallet_core::KeypairSigner::new_random();
    let created = solana_system_interface::instruction::create_account(
        &screen.key,
        &new_account.pubkey(),
        1_000_000,
        80,
        &pk(9),
    );
    let compiled = compile_v1(
        screen.key,
        vec![created],
        None,
        Some(solana_hash::Hash::new_from_array([3; 32])),
    )
    .unwrap();
    let wire = apply_local_signatures(&compiled.wire, &[&new_account]).unwrap();
    drop(new_account);
    let before = decode_v1_transaction(&wire).unwrap();
    let one_time = before.signers[1].pubkey;
    assert!(before.signers[1].valid);
    screen.load(&wire, TxSource::Wallets);
    let busy = screen.busy();
    screen.act(|| refresh_loaded(screen.session, busy));
    screen.settle().await;

    let form = screen.form();
    screen.act(|| assert_eq!(*form.error.peek(), None));
    let after = decode_v1_transaction(&screen.wire().unwrap()).unwrap();
    let fresh = after.signers[1].pubkey;
    assert_ne!(fresh, one_time);
    assert!(after.signers.iter().all(|slot| !slot.filled));
    // The new key signs with this device's.
    assert!(screen.session.local_signer_pubkeys().contains(&fresh));
    let note = screen.act(|| form.note.peek().clone().unwrap().plain());
    assert!(note.contains("one-time key"), "{note}");
}

// ---- A submit.

/// Sends once the gate is open.
struct HeldSubmit(Arc<Gate>);

impl TxSubmit for HeldSubmit {
    fn submit(
        &self,
        _rpc: Arc<dyn SolanaRpc>,
        _wire: Vec<u8>,
        _flow: FlowId,
        _label: String,
        _cluster: Cluster,
        _last_valid_height: Option<u64>,
    ) -> SubmitFut {
        let gate = self.0.clone();
        Box::pin(async move {
            gate.pass().await;
            Ok(wallet_core::TxId::Signature(
                solana_signature::Signature::from([1; 64]),
            ))
        })
    }

    fn watch_site_send(
        &self,
        _rpc: Arc<dyn SolanaRpc>,
        _returned: Vec<(Vec<u8>, FlowId)>,
        _origin: String,
        _cluster: Cluster,
    ) -> SiteSendFut {
        Box::pin(async { Vec::new() })
    }
}

#[tokio::test]
async fn a_submit_keeps_what_it_sent_on_screen_and_says_it_went() {
    let gate = Arc::new(Gate::default());
    let mut screen = Screen::submitting(SubmitHandle::new(HeldSubmit(gate.clone()))).await;
    let wire = screen.transfer(1);
    screen.load(&wire, TxSource::Pasted);
    let busy = screen.busy();
    let form = screen.form();

    gate.hold();
    screen.act(|| submit_loaded(screen.session, busy));
    screen.settle().await;
    screen.act(|| assert_eq!(*form.submission.peek(), Some(Submission::Sending)));

    gate.open();
    screen.settle().await;
    // The user goes on from there: to History, a clear screen, or back.
    assert_eq!(screen.wire().unwrap(), wire);
    screen.act(|| {
        assert!(form.last_signature.peek().is_some());
        assert_eq!(
            *form.submission.peek(),
            Some(Submission::Sent(wallet_core::TxId::Signature(
                solana_signature::Signature::from([1; 64])
            )))
        );
    });
    screen.act(|| form.clear());
    screen.act(|| assert_eq!(*form.submission.peek(), None));
}

#[tokio::test]
async fn a_refused_submit_keeps_the_transaction_for_another_try() {
    let mut screen = Screen::new().await;
    let wire = screen.transfer(1);
    screen.load(&wire, TxSource::Pasted);
    let busy = screen.busy();
    let form = screen.form();
    screen.act(|| submit_loaded(screen.session, busy));
    screen.settle().await;

    assert_eq!(screen.wire().unwrap(), wire);
    screen.act(|| {
        assert!(matches!(
            &*form.submission.peek(),
            Some(Submission::Refused(_))
        ));
        assert!(!*busy.peek());
    });
}

#[tokio::test]
async fn a_late_submit_does_not_clear_what_took_its_place() {
    let gate = Arc::new(Gate::default());
    let mut screen = Screen::submitting(SubmitHandle::new(HeldSubmit(gate.clone()))).await;
    let (sent, next) = (screen.transfer(1), screen.transfer(2));
    screen.load(&sent, TxSource::Pasted);

    gate.hold();
    let busy = screen.busy();
    screen.act(|| submit_loaded(screen.session, busy));
    screen.settle().await;
    screen.load(&next, TxSource::Pasted);
    gate.open();
    screen.settle().await;

    assert_eq!(screen.wire().unwrap(), next);
    screen.act(|| assert!(!*busy.peek()));
}

/// Keeps each wire it is asked to send, and answers once the gate is open.
#[derive(Clone, Default)]
struct KeptSubmits {
    gate: Arc<Gate>,
    wires: Arc<std::sync::Mutex<Vec<Vec<u8>>>>,
}

impl KeptSubmits {
    fn count(&self) -> usize {
        self.wires.lock().unwrap().len()
    }
}

impl TxSubmit for KeptSubmits {
    fn submit(
        &self,
        _rpc: Arc<dyn SolanaRpc>,
        wire: Vec<u8>,
        _flow: FlowId,
        _label: String,
        _cluster: Cluster,
        _last_valid_height: Option<u64>,
    ) -> SubmitFut {
        self.wires.lock().unwrap().push(wire);
        let gate = self.gate.clone();
        Box::pin(async move {
            gate.pass().await;
            Ok(sent_id())
        })
    }

    fn watch_site_send(
        &self,
        _rpc: Arc<dyn SolanaRpc>,
        _returned: Vec<(Vec<u8>, FlowId)>,
        _origin: String,
        _cluster: Cluster,
    ) -> SiteSendFut {
        Box::pin(async { Vec::new() })
    }
}

#[tokio::test]
async fn a_second_press_of_sign_before_the_first_is_done_does_nothing() {
    let submits = KeptSubmits::default();
    let mut screen = Screen::submitting(SubmitHandle::new(submits.clone())).await;
    screen.load(&screen.transfer(1), TxSource::Pasted);
    let busy = screen.busy();
    // Both land before the button is drawn disabled.
    screen.act(|| {
        sign_loaded(screen.session, busy, BlockhashOnSign::Fresh);
        sign_loaded(screen.session, busy, BlockhashOnSign::Fresh);
    });
    screen.settle().await;
    assert_eq!(submits.count(), 1);
    screen.act(|| assert!(!*busy.peek()));
}

#[tokio::test]
async fn a_press_waiting_for_the_vault_does_nothing_once_another_is_signing() {
    let submits = KeptSubmits::default();
    let mut screen = Screen::submitting(SubmitHandle::new(submits.clone())).await;
    screen.load(&screen.transfer(1), TxSource::Pasted);
    screen.kit.core.lock();
    screen.settle().await;
    let busy = screen.busy();
    screen.act(|| sign_loaded(screen.session, busy, BlockhashOnSign::Fresh));
    screen.kit.core.unlock("pw").unwrap();
    screen.settle().await;
    screen.act(|| {
        sign_loaded(screen.session, busy, BlockhashOnSign::Fresh);
        screen.session.unlock_prompt_done();
    });
    screen.settle().await;
    assert_eq!(submits.count(), 1);
}

#[tokio::test]
async fn a_transaction_being_sent_is_not_sent_or_signed_again() {
    let submits = KeptSubmits::default();
    let mut screen = Screen::submitting(SubmitHandle::new(submits.clone())).await;
    let wire = signed_by_seed(&screen.transfer(1));
    screen.load(&wire, TxSource::Pasted);
    submits.gate.hold();
    let busy = screen.busy();
    screen.act(|| {
        submit_loaded(screen.session, busy);
        submit_loaded(screen.session, busy);
    });
    screen.settle().await;
    assert_eq!(submits.count(), 1);

    // The screen was left and opened again: its buttons are new ones.
    let again = screen.busy();
    screen.act(|| {
        submit_loaded(screen.session, again);
        sign_loaded(screen.session, again, BlockhashOnSign::Fresh);
        refresh_loaded(screen.session, again);
    });
    screen.settle().await;
    submits.gate.open();
    screen.settle().await;
    assert_eq!(submits.count(), 1);
    assert_eq!(screen.wire(), Some(wire));
}

#[tokio::test]
async fn a_new_blockhash_does_not_replace_what_was_submitted_meanwhile() {
    let submits = KeptSubmits::default();
    let mut screen = Screen::submitting(SubmitHandle::new(submits.clone())).await;
    let wire = signed_by_seed(&screen.transfer(1));
    screen.load(&wire, TxSource::Pasted);
    screen.settle().await;
    screen.rpc.gate.hold();
    // Two buttons, each with its own flag.
    let (moving, sending) = (screen.busy(), screen.busy());
    screen.act(|| refresh_loaded(screen.session, moving));
    screen.settle().await;
    screen.act(|| submit_loaded(screen.session, sending));
    screen.rpc.gate.open();
    screen.settle().await;
    assert_eq!(submits.count(), 1);
    assert_eq!(screen.wire(), Some(wire));
}

#[tokio::test]
async fn what_came_of_a_submit_is_said_after_the_screen_was_left() {
    let submits = KeptSubmits::default();
    let mut screen = Screen::submitting(SubmitHandle::new(submits.clone())).await;
    screen.load(&signed_by_seed(&screen.transfer(1)), TxSource::Pasted);
    submits.gate.hold();
    screen.in_pane(|| submit_loaded(screen.session, Signal::new(false)));
    screen.settle().await;
    screen.close_pane().await;
    submits.gate.open();
    screen.settle().await;
    let form = screen.form();
    screen.act(|| assert_eq!(*form.submission.peek(), Some(Submission::Sent(sent_id()))));
}

// ---- A rebuild.

#[tokio::test]
async fn a_rebuild_goes_on_when_the_screen_is_left() {
    let mut screen = Screen::new().await;
    let (squad, stored) = stored_squad();
    let approval = compile_v1(
        screen.key,
        vec![squad.approve(1, &pk(9))],
        None,
        Some(solana_hash::Hash::new_from_array([3; 32])),
    )
    .unwrap()
    .wire;
    screen.load(&approval, TxSource::Pasted);
    screen.settle().await;
    let form = screen.form();

    screen.in_pane(|| add_checks_loaded(screen.session, stored));
    screen.act(|| assert!(*form.rebuilding.peek()));
    screen.close_pane().await;
    screen.act(|| {
        assert!(!*form.rebuilding.peek());
        // What came of it is there on the way back.
        assert!(form.checks_refused.peek().is_some());
    });
}

#[tokio::test]
async fn a_rebuild_ends_only_its_own_flag() {
    let mut screen = Screen::new().await;
    screen.load(&screen.transfer(1), TxSource::Pasted);
    screen.settle().await;
    let form = screen.form();
    screen.act(|| rebuild_loaded(screen.session));
    // Another transaction takes its place, and is being rebuilt itself.
    screen.load(&screen.transfer(2), TxSource::Pasted);
    screen.act(|| assert!(!*form.rebuilding.peek()));
    screen.act(|| {
        let mut rebuilding = form.rebuilding;
        rebuilding.set(true);
    });
    screen.settle().await;
    screen.act(|| assert!(*form.rebuilding.peek()));
}

// ---- Another network.

/// Choose another network in Settings.
fn change_network(screen: &Screen) {
    screen.act(|| crate::actions::network::use_cluster(screen.session, Cluster::MainnetBeta));
}

#[tokio::test]
async fn what_one_network_said_is_not_shown_on_another() {
    use wallet_core::relay::VectorContext;
    let mut screen = Screen::new().await;
    let wire = signed_by_seed(&screen.transfer(1));
    let told = VectorContext {
        account: pk(60),
        scheme: wallet_core::vector::SchemeId::Falcon512,
        nonce: Some([4; 32]),
        key: Some(vec![5; 3]),
        leaf_floor: 0,
        cannot_sign: Some(wallet_core::relay::CannotSign::Unfinished),
    };
    screen.act(|| {
        screen.form().load(
            SignLoad::new(wire.clone(), TxSource::Pasted)
                .with_note("a note")
                .with_vector(vec![told.clone()])
                .expiring_at(Some(9)),
        )
    });
    let tx = decode_v1_transaction(&wire).unwrap();
    screen.act(|| start_simulation(screen.session, tx));
    screen.settle().await;
    let form = screen.form();
    screen.act(|| {
        assert!(matches!(*form.simulation.peek(), SimState::Done(_)));
        let (mut behind, mut checked) = (form.stored_behind, form.blind_checked);
        let (mut height, mut refused) = (form.clock.height, form.checks_refused);
        behind.set(Some(Default::default()));
        checked.set(Some([1; 32]));
        height.set(Some((5, 0)));
        refused.set(Some(([1; 32], "no".into())));
    });

    change_network(&screen);
    screen.act(|| {
        assert!(*form.simulation.peek() == SimState::Idle);
        assert_eq!(*form.simulated_for.peek(), None);
        assert_eq!(*form.stored_behind.peek(), None);
        assert_eq!(*form.blind_checked.peek(), None);
        assert_eq!(*form.checks_refused.peek(), None);
        assert_eq!(*form.clock.expiry.peek(), None);
        assert_eq!(*form.clock.height.peek(), None);
        // Which key an account signs with is no answer of the chain's.
        assert_eq!(
            *form.vector.peek(),
            [VectorContext {
                nonce: None,
                cannot_sign: None,
                ..told
            }]
        );
        // The transaction stays, as it was signed.
        assert_eq!(form.wire.peek().as_ref(), Some(&wire));
        assert_eq!(*form.source.peek(), Some(TxSource::Pasted));
        assert!(form.note.peek().is_some());
    });
}

#[tokio::test]
async fn an_answer_from_the_network_left_behind_is_dropped() {
    let mut screen = Screen::new().await;
    let wire = screen.transfer(1);
    screen.load(&wire, TxSource::Pasted);
    screen.settle().await;
    let form = screen.form();
    let (reading, busy) = (screen.busy(), screen.busy());
    screen.rpc.gate.hold();
    screen.act(|| {
        start_simulation(screen.session, decode_v1_transaction(&wire).unwrap());
        read_stored_behind(screen.session, vec![some_target()], reading);
        refresh_loaded(screen.session, busy);
    });
    screen.settle().await;

    change_network(&screen);
    screen.rpc.gate.open();
    screen.settle().await;
    screen.act(|| {
        assert!(*form.simulation.peek() == SimState::Idle);
        assert_eq!(*form.stored_behind.peek(), None);
        assert!(!*reading.peek());
        assert!(!*busy.peek());
    });
    // Neither its limits nor its blockhash are the old network's.
    assert_eq!(screen.wire(), Some(wire));
}

#[tokio::test]
async fn a_rebuild_from_the_network_left_behind_is_dropped() {
    let mut screen = Screen::new().await;
    let (squad, stored) = stored_squad();
    let approval = compile_v1(
        screen.key,
        vec![squad.approve(1, &pk(9))],
        None,
        Some(solana_hash::Hash::new_from_array([3; 32])),
    )
    .unwrap()
    .wire;
    screen.load(&approval, TxSource::Pasted);
    screen.settle().await;
    let form = screen.form();
    screen.act(|| add_checks_loaded(screen.session, stored));
    change_network(&screen);
    screen.act(|| assert!(!*form.rebuilding.peek()));
    screen.settle().await;
    screen.act(|| assert_eq!(*form.checks_refused.peek(), None));
}

#[tokio::test]
async fn a_batch_and_a_request_set_aside_keep_nothing_of_the_network_left_behind() {
    let screen = Screen::new().await;
    let form = screen.form();
    let known = vec![wallet_core::relay::VectorContext {
        account: pk(60),
        scheme: wallet_core::vector::SchemeId::Ed25519,
        nonce: Some([4; 32]),
        key: None,
        leaf_floor: 0,
        cannot_sign: None,
    }];
    let item = |to: u8| crate::state::forms::BatchItem {
        wire: screen.transfer(to),
        tables: LookupTables::new(),
        vector: known.clone(),
        expiry: Some(BlockhashExpiry::exact(9)),
        flow: 1,
        note: None,
        signed: false,
    };
    let batch = |id: &str| crate::state::forms::BrowserBatch {
        id: id.into(),
        origin: SITE.into(),
        items: vec![item(1), item(2)],
        current: 0,
    };
    screen.act(|| {
        // The second takes the screen from the first, which is set aside.
        form.load_batch(batch("first"));
        form.load_batch(batch("second"));
    });
    change_network(&screen);
    screen.act(|| {
        let aside = form.set_aside.peek().clone();
        assert_eq!(aside[0].expiry, None);
        assert_eq!(aside[0].vector[0].nonce, None);
        let on_screen = form.batch.peek().clone().unwrap();
        for item in aside[0]
            .batch
            .iter()
            .chain([&on_screen])
            .flat_map(|batch| &batch.items)
        {
            assert_eq!(item.expiry, None);
            assert_eq!(item.vector[0].nonce, None);
        }
    });
}

// ---- The pane or dialog that started a job goes away.

#[tokio::test]
async fn a_signature_goes_on_when_the_screen_is_left() {
    let submits = KeptSubmits::default();
    let mut screen = Screen::submitting(SubmitHandle::new(submits.clone())).await;
    screen.load(&screen.transfer(1), TxSource::Pasted);
    screen.settle().await;
    let busy = screen.form().signing;
    screen.rpc.gate.hold();
    screen.in_pane(|| sign_loaded(screen.session, busy, BlockhashOnSign::Fresh));
    screen.settle().await;
    screen.close_pane().await;
    // Opened again, the button is still busy: a press does nothing.
    screen.act(|| sign_loaded(screen.session, busy, BlockhashOnSign::Fresh));
    screen.rpc.gate.open();
    screen.settle().await;
    assert!(is_signed(&screen.wire().unwrap()));
    // The press asked for it to be sent too.
    assert_eq!(submits.count(), 1);
}

#[tokio::test]
async fn a_signature_brought_in_while_this_device_signs_is_not_lost() {
    let mut screen = Screen::new().await;
    let other = KeypairSigner::new_random();
    let wire = two_signers(&screen, &other);
    let form = screen.form();
    // By itself, and as the transaction come back with it.
    let signature = |wire: &[u8]| {
        let tx = decode_v1_transaction(&signed_by(wire, &other)).unwrap();
        let theirs = wallet_core::signature_objects(&tx).pop().unwrap();
        QrObject::Signature(theirs.signed)
    };
    let whole = |wire: &[u8]| QrObject::Transaction(signed_by(wire, &other));
    for bring in [&signature as &dyn Fn(&[u8]) -> QrObject, &whole] {
        screen.load(&wire, TxSource::Pasted);
        screen.settle().await;
        screen.rpc.gate.hold();
        screen.act(|| sign_loaded(screen.session, form.signing, BlockhashOnSign::Fresh));
        screen.settle().await;
        // Refused and said, not taken and then written over.
        screen.act(|| accept(screen.session, bring(&wire), TxSource::Pasted));
        screen.act(|| assert!(form.error.peek().is_some()));
        assert_eq!(screen.wire(), Some(wire.clone()));
        screen.rpc.gate.open();
        screen.settle().await;

        let ours = screen.wire().unwrap();
        assert_ne!(ours, wire);
        assert!(!is_signed(&ours));
        screen.act(|| accept(screen.session, bring(&ours), TxSource::Pasted));
        assert!(is_signed(&screen.wire().unwrap()));
    }
}

/// A run ends its own hold on the form's flag, not that of the run that took
/// it since.
#[tokio::test]
async fn a_job_frees_only_what_it_holds() {
    let mut screen = Screen::new().await;
    let (session, form) = (screen.session, screen.form());
    let held = |busy: Signal<bool>| screen.act(|| *busy.peek());
    let (signing, own) = (form.signing, screen.busy());
    screen.load(&screen.transfer(1), TxSource::Pasted);
    let start = |busy| screen.act(|| Job::start(session, busy));

    let first = start(signing).unwrap();
    assert!(start(signing).is_none(), "started twice");
    let button = start(own).unwrap();
    for leave in [
        (|screen: &Screen| screen.load(&screen.transfer(2), TxSource::Pasted)) as fn(&Screen),
        change_network,
    ] {
        leave(&screen);
        assert!(!held(signing));
        let next = start(signing).unwrap();
        screen.act(|| assert!(!first.still_asked() && next.unchanged()));
        assert!(held(signing));
        screen.act(|| drop(next));
        assert!(!held(signing));
    }
    let next = start(signing).unwrap();
    screen.act(|| drop(first));
    assert!(held(signing), "freed another's");
    // A button's own flag has nobody else to free it.
    screen.act(|| drop(button));
    assert!(!held(own));
    screen.act(|| drop(next));

    // The transaction is the one it was for, and no longer what it was.
    let job = start(signing).unwrap();
    let (mut wire, signed) = (form.wire, signed_by_seed(&screen.transfer(2)));
    screen.act(|| {
        wire.set(Some(signed));
        assert!(job.still_asked() && !job.unchanged());
        assert!(job.finish());
    });

    let pane = screen.in_pane(|| Signal::new(false));
    let job = start(pane).unwrap();
    screen.close_pane().await;
    screen.act(|| assert!(!job.finish(), "its pane is gone"));
    assert!(screen.act(|| Job::start(session, pane)).is_none());
}

#[tokio::test]
async fn a_late_idl_note_stays_off_what_took_its_place() {
    let mut screen = Screen::new().await;
    let form = screen.form();
    for stays in [true, false] {
        screen.load(&screen.transfer(1), TxSource::Pasted);
        screen.settle().await;
        let fetching = screen.busy();
        screen.rpc.gate.hold();
        // A program each time: one that published nothing is not asked again.
        let program = pk(70 + u8::from(stays));
        screen.act(|| fetch_idls(screen.session, vec![program], fetching));
        screen.settle().await;
        if !stays {
            screen.load(&screen.transfer(2), TxSource::Pasted);
        }
        screen.rpc.gate.open();
        screen.settle().await;
        screen.act(|| {
            assert!(!*fetching.peek());
            assert_eq!(form.note.peek().is_some(), stays);
        });
    }
}

#[tokio::test]
async fn a_signature_that_waited_for_the_vault_goes_on_when_the_screen_is_left() {
    let mut screen = Screen::new().await;
    screen.load(&screen.transfer(1), TxSource::Pasted);
    screen.kit.core.lock();
    screen.settle().await;
    screen.in_pane(|| sign_loaded(screen.session, Signal::new(false), BlockhashOnSign::Fresh));
    screen.kit.core.unlock("pw").unwrap();
    screen.settle().await;
    screen.rpc.gate.hold();
    screen.act(|| screen.session.unlock_prompt_done());
    screen.settle().await;
    screen.close_pane().await;
    screen.rpc.gate.open();
    screen.settle().await;
    assert!(is_signed(&screen.wire().unwrap()));
}

/// What a dialog's job does after the unlock prompt: `opened` once the node
/// answered.
fn ask_from_a_dialog(screen: &Screen, opened: Rc<Cell<bool>>) {
    let (session, rpc) = (screen.session, screen.rpc.clone());
    screen.in_pane(|| {
        let mut busy = Signal::new(false);
        session.when_unlocked("Unlock.", move || {
            busy.set(true);
            spawn(async move {
                let _ = rpc.get_latest_blockhash_with_height().await;
                busy.set(false);
                opened.set(true);
            });
        })
    });
}

#[tokio::test]
async fn a_dialog_closed_after_the_unlock_takes_its_job_with_it() {
    let mut screen = Screen::new().await;
    for leaves in [false, true] {
        screen.kit.core.lock();
        screen.settle().await;
        let opened = Rc::new(Cell::new(false));
        ask_from_a_dialog(&screen, opened.clone());
        screen.kit.core.unlock("pw").unwrap();
        screen.settle().await;
        screen.rpc.gate.hold();
        screen.act(|| screen.session.unlock_prompt_done());
        screen.settle().await;
        if leaves {
            screen.close_pane().await;
        }
        screen.rpc.gate.open();
        screen.settle().await;
        assert_eq!(opened.get(), !leaves);
    }
}

#[tokio::test]
async fn nothing_starts_for_a_screen_left_before_the_unlock() {
    let mut screen = Screen::new().await;
    let wire = screen.transfer(1);
    screen.load(&wire, TxSource::Pasted);
    screen.kit.core.lock();
    screen.settle().await;
    screen.in_pane(|| sign_loaded(screen.session, Signal::new(false), BlockhashOnSign::Keep));
    screen.close_pane().await;
    screen.kit.core.unlock("pw").unwrap();
    screen.settle().await;
    screen.act(|| screen.session.unlock_prompt_done());
    screen.settle().await;
    assert_eq!(screen.wire(), Some(wire));
}

#[tokio::test]
async fn a_press_that_waited_for_the_vault_signs_nothing_for_another_network() {
    let mut screen = Screen::new().await;
    let wire = screen.transfer(1);
    screen.load(&wire, TxSource::Pasted);
    screen.kit.core.lock();
    screen.settle().await;
    let busy = screen.busy();
    screen.act(|| sign_loaded(screen.session, busy, BlockhashOnSign::Keep));
    change_network(&screen);
    screen.kit.core.unlock("pw").unwrap();
    screen.settle().await;
    screen.act(|| screen.session.unlock_prompt_done());
    screen.settle().await;
    assert_eq!(screen.wire(), Some(wire));
}

// ---- Arrivals.

/// A legacy transaction asking a signer unknown here to sign, which makes
/// preparing it ask the node to simulate it.
fn slow_arrival(signer: u8, to: u8) -> Vec<u8> {
    legacy_transfer(pk(signer), pk(to))
}

fn names(wire: &[u8], key: Pubkey) -> bool {
    parse_wire(wire).unwrap().static_keys.contains(&key)
}

/// A transaction this window's key and `other` both sign.
fn two_signers(screen: &Screen, other: &KeypairSigner) -> Vec<u8> {
    compile_v1(
        screen.key,
        vec![
            transfer_instruction(screen.key, pk(1)),
            transfer_instruction(other.pubkey(), pk(1)),
        ],
        None,
        Some(solana_hash::Hash::new_from_array([3; 32])),
    )
    .unwrap()
    .wire
}

/// What a fake submitter answers a send with.
fn sent_id() -> wallet_core::TxId {
    wallet_core::TxId::Signature(solana_signature::Signature::from([1; 64]))
}

fn signed_by(wire: &[u8], key: &KeypairSigner) -> Vec<u8> {
    let signers: [&dyn WalletSigner; 1] = [key];
    apply_local_signatures(wire, &signers).unwrap()
}

#[tokio::test]
async fn a_sites_transaction_signed_elsewhere_goes_back_to_the_site() {
    let mut screen = Screen::new().await;
    let wire = screen.transfer(1);
    let reply = screen.request("round", SITE, &wire);
    screen.settle().await;
    screen.act(|| {
        screen.form().load(
            SignLoad::new(wire.clone(), browser("round", SITE))
                .with_note("a note")
                .expiring_at(Some(9)),
        )
    });
    let tx = decode_v1_transaction(&wire).unwrap();
    let form = screen.form();
    let key = screen.act(|| form.simulation_key(&tx.message));
    screen.act(|| {
        let (mut state, mut marked) = (form.simulation, form.simulated_for);
        state.set(SimState::Waiting("said".into()));
        marked.set(Some(key));
    });

    // Another device signs it, and shows the whole transaction.
    let signed = signed_by_seed(&wire);
    screen.act(|| {
        accept_all(
            screen.session,
            vec![QrObject::Transaction(signed.clone())],
            TxSource::Scanned,
        )
    });
    screen.settle().await;
    let answer: Value = serde_json::from_slice(&reply.try_recv().unwrap()).unwrap();
    assert!(answer["result"]["signedTransactions"].is_array());
    assert_eq!(screen.wire(), Some(signed));
    screen.act(|| {
        assert_eq!(*form.source.peek(), Some(browser("round", SITE)));
        assert!(*form.returned.peek());
        assert_eq!(form.clock.expiry.peek().unwrap().last_valid_height, 9);
        assert!(*form.simulation.peek() == SimState::Waiting("said".into()));
        assert_eq!(*form.simulated_for.peek(), Some(key));
        let note = form.note.peek().clone().unwrap().plain();
        assert!(note.contains("Added the signature of"), "{note}");
    });
}

#[tokio::test]
async fn the_same_transaction_adds_its_signatures_and_takes_none_away() {
    let screen = Screen::new().await;
    let other = KeypairSigner::from_seed(&[8; 32]).unwrap();
    let wire = two_signers(&screen, &other);
    let (ours, theirs) = (signed_by_seed(&wire), signed_by(&wire, &other));
    let both = signed_by(&ours, &other);
    let paste = |wire: &[u8]| {
        screen.act(|| {
            accept(
                screen.session,
                QrObject::Transaction(wire.to_vec()),
                TxSource::Pasted,
            )
        })
    };
    screen.load(&ours, TxSource::Build { template: None });

    // One with nothing on it, then one whose signature does not match.
    paste(&wire);
    assert_eq!(screen.wire(), Some(ours.clone()));
    let mut wrong = theirs.clone();
    *wrong.last_mut().unwrap() ^= 1;
    paste(&wrong);
    assert_eq!(screen.wire(), Some(ours));

    paste(&theirs);
    assert_eq!(screen.wire(), Some(both));
    screen.act(|| {
        assert_eq!(
            *screen.form().source.peek(),
            Some(TxSource::Build { template: None })
        )
    });

    // Another transaction takes its place, as before.
    let next = screen.transfer(2);
    paste(&next);
    assert_eq!(screen.wire(), Some(next));
    screen.act(|| assert_eq!(*screen.form().source.peek(), Some(TxSource::Pasted)));
}

#[tokio::test]
async fn a_batch_keeps_its_place_when_one_of_it_comes_back_signed() {
    let mut screen = Screen::new().await;
    let item = |to: u8| crate::state::forms::BatchItem {
        wire: screen.transfer(to),
        tables: LookupTables::new(),
        vector: Vec::new(),
        expiry: None,
        flow: 1,
        note: None,
        signed: false,
    };
    let batch = crate::state::forms::BrowserBatch {
        id: "batch".into(),
        origin: SITE.into(),
        items: vec![item(1), item(2)],
        current: 0,
    };
    let _reply = screen.request("batch", SITE, &screen.transfer(1));
    screen.settle().await;
    let form = screen.form();
    screen.act(|| form.load_batch(batch));
    let signed = signed_by_seed(&screen.transfer(1));
    screen.act(|| {
        accept(
            screen.session,
            QrObject::Transaction(signed.clone()),
            TxSource::Scanned,
        )
    });
    screen.act(|| {
        let batch = form.batch.peek().clone().unwrap();
        assert_eq!(batch.items[0].wire, signed);
        assert!(batch.items[0].signed);
        assert_eq!(batch.current, 1);
    });
    assert_eq!(screen.wire(), Some(screen.transfer(2)));
}

#[tokio::test]
async fn a_slow_arrival_lands_when_nothing_overtakes_it() {
    let mut screen = Screen::new().await;
    let slow = slow_arrival(200, 1);
    screen.rpc.gate.hold();
    screen.act(|| {
        accept(
            screen.session,
            QrObject::Transaction(slow),
            TxSource::Pasted,
        )
    });
    screen.settle().await;
    assert_eq!(screen.wire(), None);

    screen.rpc.gate.open();
    screen.settle().await;
    assert!(names(&screen.wire().unwrap(), pk(200)));
}

#[tokio::test]
async fn a_slow_arrival_does_not_replace_a_newer_one() {
    let mut screen = Screen::new().await;
    let slow = slow_arrival(200, 1);
    let quick = screen.transfer(2);

    screen.rpc.gate.hold();
    screen.act(|| {
        accept(
            screen.session,
            QrObject::Transaction(slow),
            TxSource::Pasted,
        )
    });
    screen.settle().await;
    screen.act(|| {
        accept(
            screen.session,
            QrObject::Transaction(quick.clone()),
            TxSource::Pasted,
        )
    });
    screen.rpc.gate.open();
    screen.settle().await;

    assert_eq!(screen.wire().unwrap(), quick);
    let form = screen.form();
    screen.act(|| assert_eq!(*form.error.peek(), None));
}

#[tokio::test]
async fn the_last_of_two_slow_arrivals_is_the_one_that_stays() {
    let mut screen = Screen::new().await;
    let first = slow_arrival(200, 1);
    let last = slow_arrival(201, 2);

    screen.rpc.gate.hold();
    screen.act(|| {
        accept(
            screen.session,
            QrObject::Transaction(first),
            TxSource::Pasted,
        )
    });
    screen.settle().await;
    screen.act(|| {
        accept(
            screen.session,
            QrObject::Transaction(last),
            TxSource::Pasted,
        )
    });
    screen.settle().await;
    screen.rpc.gate.open();
    screen.settle().await;

    let shown = screen.wire().unwrap();
    assert!(names(&shown, pk(201)));
    assert!(!names(&shown, pk(200)));
}

/// A v2 transaction another device's ML-DSA-44 key pays and this window's
/// key signs too, unsigned, and that key.
fn v2_with_typed_payer(screen: &Screen) -> (Vec<u8>, wallet_core::MlDsa44Signer) {
    let typed = wallet_core::MlDsa44Signer::from_seed(&[9; 32]).unwrap();
    let mut signers = wallet_core::TypedSigners::new();
    signers.insert(typed.description()).unwrap();
    let wire = wallet_core::compile_for_signers(
        typed.pubkey(),
        vec![
            transfer_instruction(typed.pubkey(), pk(2)),
            transfer_instruction(screen.key, pk(2)),
        ],
        None,
        Some(solana_hash::Hash::new_from_array([3; 32])),
        wallet_core::ComputeBudgetSpec::default(),
        &signers,
    )
    .unwrap()
    .wire;
    (wire, typed)
}

#[tokio::test]
async fn a_scanned_v2_transaction_loads_and_takes_a_typed_signature_that_verifies() {
    use wallet_core::protocol::{decode_object, encode_object};
    let mut screen = Screen::new().await;
    let (wire, typed) = v2_with_typed_payer(&screen);
    // It crosses as codes, and is loaded as it arrived.
    let crossed =
        decode_object(&encode_object(&QrObject::Transaction(wire.clone())).unwrap()).unwrap();
    screen.act(|| accept(screen.session, crossed, TxSource::Scanned));
    screen.settle().await;
    let form = screen.form();
    screen.act(|| assert_eq!(*form.error.peek(), None));
    assert_eq!(screen.wire().unwrap(), wire);

    // The other device signs it and hands its entry back.
    let signed = apply_local_signatures(&wire, &[&typed as &dyn WalletSigner]).unwrap();
    let objects = wallet_core::signature_objects(&decode_v1_like_transaction(&signed).unwrap());
    let [object] = &objects[..] else {
        panic!("one signature");
    };
    // One changed on the way is refused, says why, and changes nothing.
    let Signed::TypedTransaction { entry } = &object.signed else {
        panic!("a typed entry");
    };
    let mut tampered = entry.clone();
    let last = tampered.len() - 1;
    tampered[last] ^= 1;
    screen.act(|| {
        accept(
            screen.session,
            QrObject::Signature(Signed::TypedTransaction { entry: tampered }),
            TxSource::Pasted,
        )
    });
    screen.settle().await;
    let said = screen.act(|| form.error.peek().clone()).unwrap();
    assert!(said.contains("does not verify"), "{said}");
    assert_eq!(screen.wire().unwrap(), wire);

    // The good one fills its entry.
    let back = decode_object(&encode_object(&QrObject::Signature(object.signed.clone())).unwrap())
        .unwrap();
    screen.act(|| accept(screen.session, back, TxSource::Scanned));
    screen.settle().await;
    screen.act(|| assert_eq!(*form.error.peek(), None));
    let now = screen.wire().unwrap();
    assert_eq!(now, signed);
    let view = parse_wire(&now).unwrap();
    assert!(view.slot_valid(0) && !view.slot_valid(1));
}

// ---- The form.

#[tokio::test]
async fn loading_or_clearing_leaves_nothing_of_the_last_transaction() {
    let screen = Screen::new().await;
    let form = screen.form();
    let wire = screen.transfer(1);
    screen.act(|| {
        form.load(
            SignLoad::new(wire.clone(), TxSource::Pasted)
                .with_note("a note")
                .expiring_at(Some(9)),
        );
        let (mut error, mut rebuilt, mut returned, mut marked, mut state) = (
            form.error,
            form.rebuilt,
            form.returned,
            form.simulated_for,
            form.simulation,
        );
        error.set(Some("wrong".into()));
        rebuilt.set(true);
        returned.set(true);
        marked.set(Some((0, [1; 32])));
        state.set(SimState::Running);
    });
    let settled = |wire_expected: Option<&[u8]>, note: bool, expiry: Option<u64>| {
        screen.act(|| {
            assert_eq!(form.wire.peek().as_deref(), wire_expected);
            assert_eq!(*form.error.peek(), None);
            assert_eq!(form.note.peek().is_some(), note);
            assert!(!*form.rebuilt.peek());
            assert!(!*form.returned.peek());
            assert_eq!(*form.simulated_for.peek(), None);
            assert!(matches!(*form.simulation.peek(), SimState::Idle));
            assert_eq!(
                (*form.clock.expiry.peek()).map(|at| at.last_valid_height),
                expiry
            );
        });
    };

    let next = screen.transfer(2);
    screen.act(|| form.load(SignLoad::new(next.clone(), TxSource::Pasted)));
    settled(Some(&next), false, None);

    screen.act(|| {
        let (mut error, mut rebuilt) = (form.error, form.rebuilt);
        error.set(Some("wrong".into()));
        rebuilt.set(true);
        form.clear();
    });
    settled(None, false, None);
}

#[tokio::test]
async fn an_empty_note_says_nothing() {
    let screen = Screen::new().await;
    let form = screen.form();
    let wire = screen.transfer(1);
    screen.act(|| {
        form.load(SignLoad::new(wire, TxSource::Pasted).with_note(""));
        assert!(form.note.peek().is_none());
    });
}

#[tokio::test]
async fn each_replacement_is_a_new_generation_and_a_signature_is_not() {
    let screen = Screen::new().await;
    let form = screen.form();
    let (one, two) = (screen.transfer(1), screen.transfer(2));
    screen.act(|| {
        let start = form.generation();
        form.load(SignLoad::new(one.clone(), TxSource::Pasted));
        let loaded = form.generation();
        assert_ne!(loaded, start);

        let mut stored = form.wire;
        stored.set(Some(signed_by_seed(&one)));
        assert!(form.still_on_screen(loaded));

        form.load(SignLoad::new(two.clone(), TxSource::Pasted));
        assert!(!form.still_on_screen(loaded));
        let again = form.generation();
        form.clear();
        assert!(!form.still_on_screen(again));
    });
}

/// A Ledger made of software: the Solana app 1.18 open, one key at every
/// path, and it signs whatever it is sent, as a user who confirms would.
mod soft_ledger {
    use super::*;
    use hw_protocol::ledger::{frame, Unframer};
    use hw_protocol::link::{Connected, DeviceHub, DeviceKind, LinkError, LinkFuture, PacketLink};
    use std::collections::VecDeque;
    use std::sync::Mutex;
    use wallet_core::{KeypairSigner, WalletSigner};

    pub struct SoftLedger {
        key: KeypairSigner,
        reject: bool,
        unframer: Unframer,
        outgoing: VecDeque<[u8; 64]>,
        signing: Vec<u8>,
    }

    impl SoftLedger {
        fn answer(&mut self, apdu: &[u8]) -> Vec<u8> {
            let (head, data) = apdu.split_at(5);
            let ok = |mut data: Vec<u8>| {
                data.extend_from_slice(&[0x90, 0x00]);
                data
            };
            match (head[0], head[1]) {
                (0xb0, 0x01) => {
                    let mut out = vec![1, 6];
                    out.extend_from_slice(b"Solana");
                    out.push(6);
                    out.extend_from_slice(b"1.18.0");
                    ok(out)
                }
                (0xe0, 0x04) => ok(vec![1, 0, 1, 18, 0]),
                (0xe0, 0x05) => ok(self.key.pubkey().to_bytes().to_vec()),
                (0xe0, 0x06 | 0x07) => {
                    self.signing.extend_from_slice(data);
                    // More chunks follow.
                    if head[3] & 0x02 != 0 {
                        return ok(Vec::new());
                    }
                    if self.reject {
                        return vec![0x69, 0x85];
                    }
                    let whole = std::mem::take(&mut self.signing);
                    let indices = usize::from(whole[1]);
                    let message = &whole[2 + 4 * indices..];
                    let signature = self.key.try_sign_message(message).unwrap();
                    ok(signature.as_ref().to_vec())
                }
                _ => vec![0x6d, 0x00],
            }
        }
    }

    impl PacketLink for SoftLedger {
        fn write(&mut self, packet: [u8; 64]) -> LinkFuture<'_, Result<(), LinkError>> {
            Box::pin(async move {
                if let Some(apdu) = self.unframer.push(&packet).unwrap() {
                    self.unframer = Unframer::default();
                    let reply = self.answer(&apdu);
                    self.outgoing.extend(frame(&reply));
                }
                Ok(())
            })
        }

        fn read(&mut self) -> LinkFuture<'_, Result<[u8; 64], LinkError>> {
            Box::pin(async move { self.outgoing.pop_front().ok_or(LinkError::Disconnected) })
        }
    }

    /// One soft Ledger, plugged in.
    pub struct SoftHub {
        pub seed: [u8; 32],
        pub reject: bool,
        pub opened: Mutex<usize>,
    }

    impl DeviceHub for SoftHub {
        fn list(&self) -> LinkFuture<'_, Result<Vec<Connected>, LinkError>> {
            Box::pin(async {
                Ok(vec![Connected {
                    id: "soft".into(),
                    kind: DeviceKind::Ledger,
                    model: Some("Nano S Plus".into()),
                }])
            })
        }

        fn open<'a>(
            &'a self,
            _id: &'a str,
        ) -> LinkFuture<'a, Result<Box<dyn PacketLink>, LinkError>> {
            *self.opened.lock().unwrap() += 1;
            let ledger = SoftLedger {
                key: KeypairSigner::from_seed(&self.seed).unwrap(),
                reject: self.reject,
                unframer: Unframer::default(),
                outgoing: VecDeque::new(),
                signing: Vec::new(),
            };
            Box::pin(async move { Ok(Box::new(ledger) as Box<dyn PacketLink>) })
        }
    }
}

/// A window whose vault holds one Ledger wallet, on a soft Ledger.
async fn ledger_screen(reject: bool) -> (Screen, Arc<soft_ledger::SoftHub>) {
    let hub = Arc::new(soft_ledger::SoftHub {
        seed: SEED,
        reject,
        opened: std::sync::Mutex::new(0),
    });
    let kit = app_core::testing::kit_with_devices(hub.clone());
    kit.core.create_vault("pw").unwrap();
    let key = wallet_core::KeypairSigner::from_seed(&SEED).unwrap();
    let key = wallet_core::WalletSigner::pubkey(&key);
    let ledger = wallet_core::WalletRecord::hardware(
        "Ledger",
        HardwareVendor::Ledger,
        key,
        "m/44'/501'/0'/0'",
    );
    kit.core
        .enroll(
            "add_hardware_wallets",
            |data| data.add_hardware_wallets(std::slice::from_ref(&ledger)),
            |book, _| wallet_core::name_offline_wallet(book, key, "Ledger"),
        )
        .unwrap();
    let rpc = Arc::new(good_node());
    let session = Rc::new(Cell::new(None));
    let pane = Rc::new(Cell::new(None));
    let mut dom = VirtualDom::new_with_props(
        app,
        Held {
            core: kit.core.clone(),
            rpc: rpc.clone(),
            submit: SubmitHandle::none(),
            session: session.clone(),
            pane: pane.clone(),
        },
    );
    dom.rebuild_in_place();
    let session = session.get().unwrap();
    let mut screen = Screen {
        kit,
        dom,
        session,
        rpc,
        key,
        pane,
    };
    screen.settle().await;
    (screen, hub)
}

#[tokio::test]
async fn sign_asks_the_ledger_and_writes_in_its_checked_signature() {
    let (mut screen, hub) = ledger_screen(false).await;
    let wire = screen.transfer(1);
    screen.load(&wire, TxSource::Pasted);

    let busy = screen.busy();
    screen.act(|| sign_loaded(screen.session, busy, BlockhashOnSign::Keep));
    screen.settle().await;

    assert!(is_signed(&screen.wire().unwrap()));
    assert_eq!(*hub.opened.lock().unwrap(), 1);
    // The dialog closed once the signature was in.
    screen.act(|| assert!(screen.session.device.peek().is_none()));
    screen.act(|| assert!(!*busy.peek()));
}

#[tokio::test]
async fn a_rejection_on_the_ledger_signs_nothing_and_says_so() {
    let (mut screen, _hub) = ledger_screen(true).await;
    let wire = screen.transfer(1);
    screen.load(&wire, TxSource::Pasted);

    let busy = screen.busy();
    screen.act(|| sign_loaded(screen.session, busy, BlockhashOnSign::Keep));
    screen.settle().await;

    assert_eq!(screen.wire().unwrap(), wire);
    let error = screen.act(|| screen.form().error.peek().clone()).unwrap();
    assert!(error.contains("rejected"), "{error}");
    let stage = screen.act(|| screen.session.device.peek().clone().map(|run| run.stage));
    assert!(matches!(
        stage,
        Some(crate::state::device::DeviceStage::Failed(_))
    ));
}

#[tokio::test]
async fn closing_the_dialog_stops_waiting_for_a_ledger_and_says_nothing() {
    // No Ledger answers, so the dialog waits on the first step.
    let hub = Arc::new(NoLedger);
    let kit = app_core::testing::kit_with_devices(hub);
    kit.core.create_vault("pw").unwrap();
    let key =
        wallet_core::WalletSigner::pubkey(&wallet_core::KeypairSigner::from_seed(&SEED).unwrap());
    let ledger = wallet_core::WalletRecord::hardware(
        "Ledger",
        HardwareVendor::Ledger,
        key,
        "m/44'/501'/0'/0'",
    );
    kit.core
        .enroll(
            "add_hardware_wallets",
            |data| data.add_hardware_wallets(std::slice::from_ref(&ledger)),
            |book, _| wallet_core::name_offline_wallet(book, key, "Ledger"),
        )
        .unwrap();
    let rpc = Arc::new(good_node());
    let session = Rc::new(Cell::new(None));
    let pane = Rc::new(Cell::new(None));
    let mut dom = VirtualDom::new_with_props(
        app,
        Held {
            core: kit.core.clone(),
            rpc: rpc.clone(),
            submit: SubmitHandle::none(),
            session: session.clone(),
            pane: pane.clone(),
        },
    );
    dom.rebuild_in_place();
    let session = session.get().unwrap();
    let mut screen = Screen {
        kit,
        dom,
        session,
        rpc,
        key,
        pane,
    };
    screen.settle().await;
    let wire = screen.transfer(1);
    screen.load(&wire, TxSource::Pasted);

    let busy = screen.busy();
    screen.act(|| sign_loaded(screen.session, busy, BlockhashOnSign::Keep));
    screen.settle().await;
    let stage = screen.act(|| screen.session.device.peek().clone().map(|run| run.stage));
    assert!(matches!(
        stage,
        Some(crate::state::device::DeviceStage::Find(_))
    ));

    screen.act(|| crate::actions::device::cancel(screen.session));
    // The job sees it at its next look for the device.
    tokio::time::sleep(Duration::from_millis(1000)).await;
    screen.settle().await;
    screen.act(|| assert!(screen.session.device.peek().is_none()));
    screen.act(|| assert!(!*busy.peek()));
    screen.act(|| assert_eq!(*screen.form().error.peek(), None));
    assert_eq!(screen.wire().unwrap(), wire);
}

/// A machine with no Ledger plugged in.
struct NoLedger;

impl hw_protocol::link::DeviceHub for NoLedger {
    fn list(
        &self,
    ) -> hw_protocol::link::LinkFuture<
        '_,
        Result<Vec<hw_protocol::link::Connected>, hw_protocol::link::LinkError>,
    > {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn open<'a>(
        &'a self,
        _id: &'a str,
    ) -> hw_protocol::link::LinkFuture<
        'a,
        Result<Box<dyn hw_protocol::link::PacketLink>, hw_protocol::link::LinkError>,
    > {
        Box::pin(async { Err(hw_protocol::link::LinkError::Disconnected) })
    }
}

#[tokio::test]
async fn a_ledger_authority_signs_its_authorization_then_the_payer_signs_the_relay() {
    let (mut screen, _hub) = ledger_screen(false).await;
    // A hot wallet relays and pays.
    let payer = wallet_core::WalletRecord::from_keypair_seed("Payer", [8; 32]);
    let payer_key = payer.address().unwrap();
    let signers = vec![wallet_core::NewSigner {
        pubkey: payer_key,
        label: payer.label.clone(),
        origin: wallet_core::Origin::Imported,
        wallet: payer,
    }];
    screen
        .kit
        .core
        .enroll(
            "add_signers",
            |data| data.add_signers(&signers),
            |book, _| wallet_core::name_signers(book, &signers),
        )
        .unwrap();
    screen.settle().await;
    let address = wallet_core::programmatic::programmatic_signer_address(&screen.key);
    let plain = compile_v1(
        payer_key,
        vec![transfer_instruction(address, pk(2))],
        None,
        Some(solana_hash::Hash::new_from_array([3; 32])),
    )
    .unwrap()
    .wire;
    let wrapped = wallet_core::relay::wrap_for_programmatic(
        &decode_v1_transaction(&plain).unwrap(),
        &[screen.key],
        wallet_core::programmatic::SignerNonce {
            account: pk(9),
            authority: address,
            value: solana_hash::Hash::new_from_array([4; 32]),
        },
        payer_key,
        solana_hash::Hash::new_from_array([3; 32]),
    )
    .unwrap();
    screen.load(&wrapped, TxSource::Pasted);

    let busy = screen.busy();
    screen.act(|| sign_loaded(screen.session, busy, BlockhashOnSign::Keep));
    screen.settle().await;
    let after_first = decode_v1_transaction(&screen.wire().unwrap()).unwrap();
    assert!(wallet_core::relay::authority_slots(&after_first)
        .iter()
        .all(|slot| slot.signed));
    assert!(
        !is_signed(&screen.wire().unwrap()),
        "the relay waits for the next press"
    );

    screen.act(|| sign_loaded(screen.session, busy, BlockhashOnSign::Keep));
    screen.settle().await;
    assert!(is_signed(&screen.wire().unwrap()));
    screen.act(|| assert_eq!(*screen.form().error.peek(), None));
}

/// A window whose vault holds one Keystone wallet, at `SEED`'s key.
async fn keystone_screen() -> Screen {
    let kit = kit();
    kit.core.create_vault("pw").unwrap();
    let key =
        wallet_core::WalletSigner::pubkey(&wallet_core::KeypairSigner::from_seed(&SEED).unwrap());
    let mut keystone = wallet_core::WalletRecord::hardware(
        "Keystone",
        HardwareVendor::Keystone,
        key,
        "m/44'/501'/0'/0'",
    );
    keystone.kind.set_hardware_device(Some("e9181cf3".into()));
    kit.core
        .enroll(
            "add_hardware_wallets",
            |data| data.add_hardware_wallets(std::slice::from_ref(&keystone)),
            |book, _| wallet_core::name_offline_wallet(book, key, "Keystone"),
        )
        .unwrap();
    let rpc = Arc::new(good_node());
    let session = Rc::new(Cell::new(None));
    let pane = Rc::new(Cell::new(None));
    let mut dom = VirtualDom::new_with_props(
        app,
        Held {
            core: kit.core.clone(),
            rpc: rpc.clone(),
            submit: SubmitHandle::none(),
            session: session.clone(),
            pane: pane.clone(),
        },
    );
    dom.rebuild_in_place();
    let session = session.get().unwrap();
    let mut screen = Screen {
        kit,
        dom,
        session,
        rpc,
        key,
        pane,
    };
    screen.settle().await;
    screen
}

#[tokio::test]
async fn a_keystone_is_shown_the_request_and_its_scanned_signature_goes_in() {
    use hw_protocol::keystone::{SolSignature, SOL_SIGNATURE};
    let mut screen = keystone_screen().await;
    let wire = screen.transfer(1);
    screen.load(&wire, TxSource::Pasted);

    let busy = screen.busy();
    screen.act(|| sign_loaded(screen.session, busy, BlockhashOnSign::Keep));
    screen.settle().await;
    let trip = screen
        .act(|| screen.session.device.peek().clone())
        .and_then(|run| run.keystone)
        .expect("the dialog shows the request");
    let message = decode_v1_transaction(&wire).unwrap().message;
    let key = KeypairSigner::from_seed(&SEED).unwrap();

    // A signature of another request is not taken.
    let other = SolSignature {
        request_id: Some([1; 16]),
        signature: key.try_sign_message(&message).unwrap().into(),
    };
    screen.act(|| {
        crate::actions::device::keystone_scanned(screen.session, SOL_SIGNATURE, &other.to_cbor())
    });
    let problem = screen.act(|| {
        screen
            .session
            .device
            .peek()
            .clone()
            .and_then(|run| run.keystone?.problem)
    });
    assert!(problem.unwrap().contains("another request"));

    let answer = SolSignature {
        request_id: Some(trip.id),
        signature: key.try_sign_message(&message).unwrap().into(),
    };
    screen.act(|| {
        crate::actions::device::keystone_scanned(screen.session, SOL_SIGNATURE, &answer.to_cbor())
    });
    tokio::time::sleep(Duration::from_millis(400)).await;
    screen.settle().await;
    assert!(is_signed(&screen.wire().unwrap()));
    screen.act(|| assert!(screen.session.device.peek().is_none()));
}

#[test]
fn a_keystone_export_gives_its_solana_accounts_and_fingerprint() {
    use ur_codec::Value;
    let key = |byte: u8, account: u64| {
        let path = Value::Tag(
            304,
            Box::new(Value::Map(vec![(
                Value::Uint(1),
                Value::Array(vec![
                    Value::Uint(44),
                    Value::Bool(true),
                    Value::Uint(501),
                    Value::Bool(true),
                    Value::Uint(account),
                    Value::Bool(true),
                    Value::Uint(0),
                    Value::Bool(true),
                ]),
            )])),
        );
        Value::Tag(
            303,
            Box::new(Value::Map(vec![
                (Value::Uint(3), Value::Bytes(vec![byte; 32])),
                (Value::Uint(6), path),
            ])),
        )
    };
    let export = Value::Map(vec![
        (Value::Uint(1), Value::Uint(0xe918_1cf3)),
        (Value::Uint(2), Value::Array(vec![key(5, 0), key(6, 1)])),
        (Value::Uint(3), Value::Text("Keystone 3 Pro".into())),
        (Value::Uint(5), Value::Text("3.2.0".into())),
    ])
    .encode();
    let found = crate::actions::device::keystone_export("crypto-multi-accounts", &export).unwrap();
    assert_eq!(found.device.as_deref(), Some("e9181cf3"));
    assert_eq!(found.keys.len(), 2);
    assert_eq!(found.keys[1].path, "m/44'/501'/1'/0'");
    assert_eq!(found.keys[0].pubkey, Pubkey::new_from_array([5; 32]));

    // Firmware that reads no v1 is refused.
    let old = Value::Map(vec![
        (Value::Uint(1), Value::Uint(1)),
        (Value::Uint(2), Value::Array(vec![key(5, 0)])),
        (Value::Uint(5), Value::Text("2.9.0".into())),
    ])
    .encode();
    let refused = crate::actions::device::keystone_export("crypto-multi-accounts", &old);
    assert!(refused.unwrap_err().contains("3.0.6"));
    assert!(crate::actions::device::keystone_export("sol-signature", &export).is_err());
}

/// A Trezor made of software: firmware 2.13.1, one key at every path. It
/// asks for a button before it signs, and signs what it is sent.
mod soft_trezor {
    use hw_protocol::link::{Connected, DeviceHub, DeviceKind, LinkError, LinkFuture, PacketLink};
    use hw_protocol::trezor::{frame, Message, Unframer};
    use std::collections::VecDeque;
    use wallet_core::{KeypairSigner, WalletSigner};

    struct SoftTrezor {
        key: KeypairSigner,
        unframer: Unframer,
        outgoing: VecDeque<[u8; 64]>,
        /// The message a button press is waited on for.
        waiting: Option<Vec<u8>>,
    }

    fn varint(bytes: &[u8], at: &mut usize) -> u64 {
        let mut value = 0u64;
        let mut shift = 0;
        loop {
            let byte = bytes[*at];
            *at += 1;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return value;
            }
            shift += 7;
        }
    }

    /// Field 2, the bytes a `SolanaSignTx` signs.
    fn field_two(body: &[u8]) -> Vec<u8> {
        let mut at = 0;
        while at < body.len() {
            let key = varint(body, &mut at);
            match key & 7 {
                0 => {
                    varint(body, &mut at);
                }
                _ => {
                    let len = varint(body, &mut at) as usize;
                    if key >> 3 == 2 {
                        return body[at..at + len].to_vec();
                    }
                    at += len;
                }
            }
        }
        Vec::new()
    }

    fn with_bytes(kind: u16, bytes: &[u8]) -> Message {
        let mut body = vec![(1 << 3) | 2, bytes.len() as u8];
        body.extend_from_slice(bytes);
        Message::new(kind, body)
    }

    impl SoftTrezor {
        fn answer(&mut self, message: Message) -> Message {
            match message.kind {
                // Features: 2.13.1, a Safe 5.
                0 => {
                    let mut body = vec![2 << 3, 2, 3 << 3, 13, 4 << 3, 1, 0xe2, 0x02, 4];
                    body.extend_from_slice(b"T3T1");
                    Message::new(17, body)
                }
                900 => with_bytes(901, &self.key.pubkey().to_bytes()),
                904 => {
                    self.waiting = Some(field_two(&message.body));
                    Message::new(26, Vec::new())
                }
                27 => {
                    let signed = self.waiting.take().unwrap_or_default();
                    let signature = self.key.try_sign_message(&signed).unwrap();
                    with_bytes(905, signature.as_ref())
                }
                _ => Message::new(3, Vec::new()),
            }
        }
    }

    impl PacketLink for SoftTrezor {
        fn write(&mut self, packet: [u8; 64]) -> LinkFuture<'_, Result<(), LinkError>> {
            Box::pin(async move {
                if let Some(message) = self.unframer.push(&packet).unwrap() {
                    self.unframer = Unframer::default();
                    let reply = self.answer(message);
                    self.outgoing.extend(frame(&reply));
                }
                Ok(())
            })
        }

        fn read(&mut self) -> LinkFuture<'_, Result<[u8; 64], LinkError>> {
            Box::pin(async move { self.outgoing.pop_front().ok_or(LinkError::Disconnected) })
        }
    }

    pub struct SoftHub {
        pub seed: [u8; 32],
    }

    impl DeviceHub for SoftHub {
        fn list(&self) -> LinkFuture<'_, Result<Vec<Connected>, LinkError>> {
            Box::pin(async {
                Ok(vec![Connected {
                    id: "usb:soft".into(),
                    kind: DeviceKind::Trezor,
                    model: None,
                }])
            })
        }

        fn open<'a>(
            &'a self,
            _id: &'a str,
        ) -> LinkFuture<'a, Result<Box<dyn PacketLink>, LinkError>> {
            let trezor = SoftTrezor {
                key: KeypairSigner::from_seed(&self.seed).unwrap(),
                unframer: Unframer::default(),
                outgoing: VecDeque::new(),
                waiting: None,
            };
            Box::pin(async move { Ok(Box::new(trezor) as Box<dyn PacketLink>) })
        }
    }
}

#[tokio::test]
async fn sign_asks_the_trezor_answers_its_button_and_writes_in_its_signature() {
    let hub = Arc::new(soft_trezor::SoftHub { seed: SEED });
    let kit = app_core::testing::kit_with_devices(hub);
    kit.core.create_vault("pw").unwrap();
    let key =
        wallet_core::WalletSigner::pubkey(&wallet_core::KeypairSigner::from_seed(&SEED).unwrap());
    let trezor = wallet_core::WalletRecord::hardware(
        "Trezor",
        HardwareVendor::Trezor,
        key,
        "m/44'/501'/0'/0'",
    );
    kit.core
        .enroll(
            "add_hardware_wallets",
            |data| data.add_hardware_wallets(std::slice::from_ref(&trezor)),
            |book, _| wallet_core::name_offline_wallet(book, key, "Trezor"),
        )
        .unwrap();
    let rpc = Arc::new(good_node());
    let session = Rc::new(Cell::new(None));
    let pane = Rc::new(Cell::new(None));
    let mut dom = VirtualDom::new_with_props(
        app,
        Held {
            core: kit.core.clone(),
            rpc: rpc.clone(),
            submit: SubmitHandle::none(),
            session: session.clone(),
            pane: pane.clone(),
        },
    );
    dom.rebuild_in_place();
    let session = session.get().unwrap();
    let mut screen = Screen {
        kit,
        dom,
        session,
        rpc,
        key,
        pane,
    };
    screen.settle().await;
    let wire = screen.transfer(1);
    screen.load(&wire, TxSource::Pasted);

    let busy = screen.busy();
    screen.act(|| sign_loaded(screen.session, busy, BlockhashOnSign::Keep));
    screen.settle().await;
    assert!(is_signed(&screen.wire().unwrap()));
    screen.act(|| assert!(screen.session.device.peek().is_none()));
    screen.act(|| assert_eq!(*screen.form().error.peek(), None));
}

// ---- What a proposal holds, added to its approval.

/// Transaction 1 of a v4 multisig as the program stored it on a local chain,
/// as wallet-flows' tests read it.
const STORED_MULTISIG: &str = "d9a5e44daa78c870fe9cc9c9cd9b18266e9f23d17ba3babdb928f35f539137b7";
const STORED_TRANSACTION: &str = "a8faa264510ea2cfd9a5e44daa78c870fe9cc9c9cd9b18266e9f23d17ba3babdb928f35f539137b735a8380093a2d2386c1b25d1024507dbc5ae3ac66a3e65a3f6f192dee20896d30100000000000000ff00ff0000000001010103000000cd14d8623ad6e0db012f89806e133cc3326376b5c15ff369d4e7df8821d6eb07e2649cd17279322c1945b9c13b9d8f063e52f3723d3e70d81b9f339357aa3670000000000000000000000000000000000000000000000000000000000000000001000000020200000000010c00000002000000443322110000000000000000";

fn stored_squad() -> (
    wallet_core::squads::Squad,
    wallet_core::squads::VaultTransaction,
) {
    let address: [u8; 32] = hex::decode(STORED_MULTISIG).unwrap().try_into().unwrap();
    let squad = wallet_core::squads::Squad {
        program: wallet_core::squads::SquadsProgram::V4,
        address: Pubkey::new_from_array(address),
    };
    let data = hex::decode(STORED_TRANSACTION).unwrap();
    match squad.parse_transaction(&data) {
        Some(wallet_core::squads::StoredAccount::Vault(stored)) => (squad, stored),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_refusal_to_add_what_a_proposal_holds_stays_with_its_message() {
    let mut screen = Screen::new().await;
    let (squad, stored) = stored_squad();
    // Member pk(9) signs elsewhere; this window's key pays.
    let approval = compile_v1(
        screen.key,
        vec![squad.approve(1, &pk(9))],
        None,
        Some(solana_hash::Hash::new_from_array([3; 32])),
    )
    .unwrap()
    .wire;
    screen.load(&approval, TxSource::Pasted);
    screen.settle().await;
    let form = screen.form();

    // The node holds no such proposal: nothing changes but the sentence.
    screen.act(|| add_checks_loaded(screen.session, stored.clone()));
    screen.settle().await;
    assert_eq!(screen.wire(), Some(approval.clone()));
    assert!(!screen.act(|| *form.rebuilding.peek()));
    let digest = parse_wire(&approval)
        .map(|view| sha256_bytes(&view.message))
        .unwrap();
    assert_eq!(
        screen.act(|| form.checks_refused.peek().clone()),
        Some((
            digest,
            wallet_flows::proposal_checks::PROPOSAL_UNREAD.to_string()
        ))
    );
    assert_eq!(screen.act(|| form.note.peek().clone()), None);

    // Another transaction starts over.
    screen.load(&screen.transfer(2), TxSource::Pasted);
    assert_eq!(screen.act(|| form.checks_refused.peek().clone()), None);
}

/// What a site's sign request and the Sign button sign by: the Vector
/// accounts as the node has them now, over what the rebuild was told. An
/// account moved since is marked so whatever the rebuild said, and signing
/// refuses it; with no node, or one that cannot answer, what was told.
#[tokio::test]
async fn signing_goes_by_the_accounts_as_the_node_has_them_now() {
    use wallet_core::relay::{CannotSign, VectorContext};
    use wallet_core::vector::SchemeId;
    use wallet_flows::testing::{vector_ed25519_account, vector_transfer};
    let key = wallet_core::KeypairSigner::new_random()
        .pubkey()
        .to_bytes()
        .to_vec();
    let (wire, account) = vector_transfer(&key);
    let told = vec![VectorContext {
        account,
        scheme: SchemeId::Ed25519,
        nonce: Some([4; 32]),
        key: Some(key.clone()),
        leaf_floor: 0,
        cannot_sign: None,
    }];

    let moved = FakeRpc::default().with_account(account, vector_ed25519_account(&key, &[9; 32]));
    let (read, answered) = read_known(Some(&moved), &wire, told.clone()).await;
    assert!(answered);
    assert_eq!(
        read[0].cannot_sign,
        Some(CannotSign::Moved {
            now: Some(SchemeId::Ed25519)
        })
    );

    let held = FakeRpc::default().with_account(account, vector_ed25519_account(&key, &key));
    let (read, answered) = read_known(Some(&held), &wire, told.clone()).await;
    assert!(answered);
    assert_eq!(read[0].cannot_sign, None);

    let down = FakeRpc {
        offline: true,
        ..FakeRpc::default()
    };
    assert_eq!(
        read_known(Some(&down), &wire, told.clone()).await,
        (told.clone(), false)
    );
    assert_eq!(read_known(None, &wire, told.clone()).await, (told, false));
}

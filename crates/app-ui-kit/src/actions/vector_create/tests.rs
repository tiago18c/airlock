//! A MAYO-2 account's creation run, on a node whose answers a test sets:
//! what Review and Sign says of the step on screen, and what Next step does
//! when the node is behind or the next step cannot be made.

use super::*;
use crate::state::session::OnlineHooks;
use crate::state::submit::SubmitHandle;
use crate::state::use_session;
use app_core::testing::{kit, Kit};
use app_core::Core;
use dioxus::dioxus_core::{NoOpMutations, ScopeId, VirtualDom};
use dioxus::prelude::*;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use wallet_core::vector::{address, seed, SchemeId, HEADER_LEN, PROGRAM_ID};
use wallet_core::{Authority, NewSigner, Origin, RawAccount, SolanaRpc, WalletRecord};
use wallet_flows::testing::FakeRpc;

#[derive(Clone)]
struct Held {
    core: Core,
    rpc: Arc<FakeRpc>,
    session: Rc<Cell<Option<Session>>>,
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
    let session = use_session(core, hooks, SubmitHandle::none());
    held.session.set(Some(session));
    rsx! {}
}

/// The account of the MAYO-2 `key`, `len` bytes of it created, its nonce
/// still clear; with `finished`, a nonce.
fn mayo2_account(key: &[u8], len: usize, finished: bool) -> RawAccount {
    let mut data = vec![0u8; len];
    if finished {
        data[..32].fill(4);
    }
    data[32..64].copy_from_slice(&seed(SchemeId::Mayo2, key));
    data[64..96].copy_from_slice(SchemeId::Mayo2.verifier().as_ref());
    wallet_flows::testing::vector_lens(&mut data, SchemeId::Mayo2);
    data[HEADER_LEN..HEADER_LEN + key.len()].copy_from_slice(key);
    RawAccount {
        lamports: 1,
        data,
        owner: PROGRAM_ID,
        executable: false,
        rent_epoch: 0,
    }
}

/// The length two of the six transactions leave.
const AFTER_TWO: usize = 112 + 2928 + 7 * 1024 + 3 * 10 * 1024;

/// A window over a vault with a hot key that pays fees, and a MAYO-2
/// Vector wallet of a key another device holds, paid by it, on a node that
/// has its account as `account` says.
struct Screen {
    _kit: Kit,
    dom: VirtualDom,
    session: Session,
    vector: WalletId,
}

impl Screen {
    async fn new(account: impl FnOnce(&[u8]) -> Option<RawAccount>) -> Self {
        let kit = kit();
        kit.core.create_vault("pw").unwrap();
        let fees = WalletRecord::from_keypair_seed("Fees", [7; 32]);
        let signers = vec![NewSigner {
            pubkey: fees.address().unwrap(),
            label: "Fees".into(),
            origin: Origin::Imported,
            wallet: fees.clone(),
        }];
        kit.core
            .enroll(
                "add_signers",
                |data| data.add_signers(&signers),
                |book, _| wallet_core::name_signers(book, &signers),
            )
            .unwrap();
        let (key, _) = wallet_core::vector::new_held_key(SchemeId::Mayo2);
        let mut wallet = WalletRecord::vector(
            "Treasury MAYO",
            SchemeId::Mayo2,
            PROGRAM_ID,
            key.clone(),
            Authority::Outside,
        );
        wallet.kind.set_fee_payer(Some(fees.id));
        let vector = wallet.id;
        let mut rpc = FakeRpc::default();
        if let Some(raw) = account(&key) {
            rpc = rpc.with_account(address(&PROGRAM_ID, SchemeId::Mayo2, &key).unwrap(), raw);
        }
        let held = Rc::new(Cell::new(None));
        let mut dom = VirtualDom::new_with_props(
            app,
            Held {
                core: kit.core.clone(),
                rpc: Arc::new(rpc),
                session: held.clone(),
            },
        );
        dom.rebuild_in_place();
        let session = held.get().unwrap();
        dom.in_scope(ScopeId::ROOT, || session.add_contract_wallet(wallet))
            .unwrap();
        Self {
            _kit: kit,
            dom,
            session,
            vector,
        }
    }

    fn act<R>(&self, then: impl FnOnce(Session) -> R) -> R {
        self.dom.in_scope(ScopeId::ROOT, || then(self.session))
    }

    /// Run `fut`, made with the session, inside the window until it ends.
    async fn run<F>(&mut self, fut: impl FnOnce(Session) -> F) -> F::Output
    where
        F: std::future::Future + 'static,
        F::Output: 'static,
    {
        let out = Rc::new(std::cell::RefCell::new(None));
        let put = out.clone();
        let fut = fut(self.session);
        self.dom.in_scope(ScopeId::ROOT, || {
            spawn(async move {
                let done = fut.await;
                *put.borrow_mut() = Some(done);
            })
        });
        for _ in 0..400 {
            let _ = tokio::time::timeout(
                std::time::Duration::from_millis(10),
                self.dom.wait_for_work(),
            )
            .await;
            self.dom.render_immediate(&mut NoOpMutations);
            if let Some(done) = out.borrow_mut().take() {
                return done;
            }
        }
        panic!("it did not end");
    }

    fn run_state(&self) -> Option<VectorCreateRun> {
        self.act(|session| session.forms.vector_create.run.peek().clone())
    }

    /// The run, begun with no account, as it would be once transaction
    /// `step` of six, built from an account `from_len` long and adding
    /// two calls' 20 KiB to it, was on screen and landed.
    fn landed(&self, step: usize, from_len: Option<usize>) {
        let id = self.vector;
        self.act(|session| {
            let flow = *session.forms.sign.flow.peek();
            let mut run = session.forms.vector_create.run;
            run.set(Some(VectorCreateRun {
                wallet: id,
                label: "Treasury MAYO".into(),
                step,
                of: 6,
                finishes: false,
                flow,
                from_len,
                to_len: from_len.unwrap_or_default() + 20 * 1024,
            }));
        });
    }
}

/// Initialize puts the transaction the chain has next on the Sign screen,
/// and Review and Sign says which of the run's it is, and whose account.
/// Begun with the account part way, the run counts from there: how many
/// made it so far is not known, so it says it finishes the account.
#[tokio::test]
async fn review_and_sign_says_which_transaction_of_the_creation_is_on_screen() {
    let mut screen = Screen::new(|key| Some(mayo2_account(key, AFTER_TWO, false))).await;
    let id = screen.vector;
    screen.run(move |session| start(session, id)).await.unwrap();
    let run = screen.run_state().expect("a run of four");
    assert_eq!(
        (run.step, run.of, run.finishes, run.from_len),
        (1, 4, true, Some(AFTER_TWO))
    );
    let line = screen.act(|session| creation_line(&session)).unwrap();
    assert_eq!(
        line,
        "Transaction 1 of the 4 that finish the account of Treasury MAYO. The wallet cannot sign until the last has landed."
    );
    assert_eq!(
        screen.act(|session| step_on_screen(&session)),
        Some((1, 4, true))
    );
}

/// From nothing, the run counts every transaction of the creation.
#[tokio::test]
async fn a_run_from_nothing_says_it_creates_the_account() {
    let mut screen = Screen::new(|_| None).await;
    let id = screen.vector;
    screen.run(move |session| start(session, id)).await.unwrap();
    let run = screen.run_state().expect("a run of six");
    assert_eq!((run.step, run.of, run.finishes), (1, 6, false));
    let line = screen.act(|session| creation_line(&session)).unwrap();
    assert!(
        line.starts_with("Transaction 1 of the 6 that create the account of Treasury MAYO."),
        "{line}"
    );
}

/// A node that still has the account as the landed transaction found it
/// would offer the same transaction again: Next step says the node is
/// behind, puts nothing new on screen, and keeps the run to ask again.
#[tokio::test]
async fn next_step_on_a_node_that_is_behind_says_so_and_keeps_the_run() {
    let mut screen = Screen::new(|key| Some(mayo2_account(key, AFTER_TWO, false))).await;
    screen.landed(3, Some(AFTER_TWO));
    let on_sign = screen.act(|session| session.forms.sign.wire.peek().clone());
    let behind = screen.run(next).await.unwrap_err();
    let NotNext::Behind(words) = behind else {
        panic!("not behind: {behind:?}");
    };
    assert!(words.starts_with("Transaction 3 of 6 landed, but the node does not show it yet"));
    assert!(words.contains("Press Next step again"), "{words}");
    assert_eq!(screen.run_state().map(|run| run.step), Some(3));
    assert_eq!(
        screen.act(|session| session.forms.sign.wire.peek().clone()),
        on_sign
    );
}

/// Once the node has the account past where the landed one found it, Next
/// step plans the one the chain has next.
#[tokio::test]
async fn next_step_once_the_node_caught_up_puts_the_next_transaction_on_screen() {
    let mut screen = Screen::new(|key| Some(mayo2_account(key, AFTER_TWO, false))).await;
    screen.landed(2, Some(AFTER_TWO - 20 * 1024));
    screen.run(next).await.unwrap();
    // The run's third, of its two and the four the account has left.
    let run = screen.run_state().expect("the run goes on");
    assert_eq!((run.step, run.of, run.finishes), (3, 6, false));
    assert!(screen
        .act(|session| session.forms.sign.wire.peek().clone())
        .is_some());
}

/// Should the chain have more than the run's own transactions made, one
/// it did not send landed too: the run counts its own and those left, and
/// says they finish the account.
#[tokio::test]
async fn next_step_past_what_the_run_sent_says_it_finishes_the_account() {
    let mut screen = Screen::new(|key| Some(mayo2_account(key, AFTER_TWO, false))).await;
    // Its first, from nothing, left the key and two calls; another
    // transaction's two more are there too.
    screen.landed(1, None);
    screen.act(|session| {
        let mut run = session.forms.vector_create.run;
        let mut landed = run.peek().clone().expect("a run");
        landed.to_len = 112 + 2928 + 17 * 1024;
        run.set(Some(landed));
    });
    screen.run(next).await.unwrap();
    let run = screen.run_state().expect("the run goes on");
    assert_eq!((run.step, run.of, run.finishes), (2, 5, true));
    let line = screen.act(|session| creation_line(&session)).unwrap();
    assert!(
        line.starts_with("Transaction 2 of the 5 that finish the account of Treasury MAYO."),
        "{line}"
    );
}

/// A next transaction that cannot be made ends the run and says so, with
/// where to go on: here the account is already complete.
#[tokio::test]
async fn next_step_that_cannot_be_made_ends_the_run_and_says_where_to_go_on() {
    let whole = SchemeId::Mayo2.account_len();
    let mut screen = Screen::new(|key| Some(mayo2_account(key, whole, true))).await;
    screen.landed(5, Some(AFTER_TWO));
    let failed = screen.run(next).await.unwrap_err();
    let NotNext::Failed(words) = failed else {
        panic!("not failed: {failed:?}");
    };
    assert!(
        words.starts_with("Transaction 5 of 6 landed, but the next one could not be made"),
        "{words}"
    );
    assert!(words.contains("already initialized"), "{words}");
    assert!(
        words.contains("Initialize in the wallet's Settings goes on"),
        "{words}"
    );
    assert_eq!(screen.run_state(), None);
}

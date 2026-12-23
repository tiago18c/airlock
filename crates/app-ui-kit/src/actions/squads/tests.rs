//! Reading multisigs again through the real session, on a window with no
//! screen drawn, against a node written out in the test.

use super::*;
use crate::actions::wallets::{add_existing_squad, create_squad};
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
use wallet_core::squads::{SquadsMember, SquadsProgram, PERMISSION_ALL, PERMISSION_VOTE};
use wallet_core::{Cluster, NewSigner, Origin, RawAccount, SolanaRpc, WalletRecord};
use wallet_flows::testing::{multisig_account, pk, FakeRpc};

#[derive(Clone)]
struct Held {
    core: Core,
    rpc: Node,
    session: Rc<Cell<Option<Session>>>,
}

/// The node the window reads, which a test can change: another network, or
/// the same one later.
type Node = Arc<std::sync::Mutex<Arc<FakeRpc>>>;

fn app(held: Held) -> Element {
    let core = use_hook(|| CopyValue::new(held.core.clone()));
    let rpc = held.rpc.clone();
    let hooks = OnlineHooks::new(
        move || Ok(rpc.lock().unwrap().clone() as Arc<dyn SolanaRpc>),
        || {},
        || {},
        || Box::pin(async { Ok(String::new()) }),
    );
    let session = use_session(core, hooks, SubmitHandle::none());
    held.session.set(Some(session));
    rsx! {}
}

/// The two hot keys every screen holds, by their seeds.
fn hot(label: &str, seed: u8) -> NewSigner {
    let wallet = WalletRecord::from_keypair_seed(label, [seed; 32]);
    NewSigner {
        pubkey: wallet.address().unwrap(),
        label: label.into(),
        origin: Origin::Imported,
        wallet,
    }
}

fn key_a() -> Pubkey {
    hot("A", 7).pubkey
}

fn key_b() -> Pubkey {
    hot("B", 8).pubkey
}

/// A window over a vault with two hot keys, A and B.
struct Screen {
    kit: Kit,
    dom: VirtualDom,
    session: Session,
    a: WalletId,
    b: WalletId,
    node: Node,
}

impl Screen {
    async fn new(rpc: FakeRpc) -> Self {
        let kit = kit();
        kit.core.create_vault("pw").unwrap();
        let signers = vec![hot("A", 7), hot("B", 8)];
        let (a, b) = (signers[0].wallet.id, signers[1].wallet.id);
        kit.core
            .enroll(
                "add_signers",
                |data| data.add_signers(&signers),
                |book, _| wallet_core::name_signers(book, &signers),
            )
            .unwrap();
        let session = Rc::new(Cell::new(None));
        let node = Arc::new(std::sync::Mutex::new(Arc::new(rpc)));
        let mut dom = VirtualDom::new_with_props(
            app,
            Held {
                core: kit.core.clone(),
                rpc: node.clone(),
                session: session.clone(),
            },
        );
        dom.rebuild_in_place();
        let session = session.get().unwrap();
        let mut screen = Self {
            kit,
            dom,
            session,
            a,
            b,
            node,
        };
        screen.settle().await;
        screen
    }

    /// The window reads `rpc` from now on, on `cluster`.
    fn move_to(&self, cluster: Cluster, rpc: FakeRpc) {
        *self.node.lock().unwrap() = Arc::new(rpc);
        self.act(|| self.session.edit_workspace(|ws| ws.cluster = cluster));
    }

    /// The address wallet `id` is shown with.
    fn address(&self, id: WalletId) -> Option<Pubkey> {
        self.act(|| {
            self.session
                .wallet_summaries()
                .into_iter()
                .find(|wallet| wallet.id == id)
                .unwrap()
                .address
        })
    }

    /// Nothing offers wallet `id` at `vault` to receive on or to act with.
    fn offers_nowhere(&self, id: WalletId, vault: Pubkey) {
        assert_eq!(self.address(id), None);
        self.act(|| {
            assert!(self.session.cannot_receive(&vault));
            assert!(self.session.wallet_at(&vault).is_none());
            assert!(self.session.route_of(id).is_err());
            let shared = self.session.shareable_accounts();
            assert!(shared.iter().all(|account| account.pubkey != vault));
        });
    }

    fn act<R>(&self, then: impl FnOnce() -> R) -> R {
        self.dom.in_scope(ScopeId::ROOT, then)
    }

    async fn settle(&mut self) {
        for _ in 0..4 {
            let _ = tokio::time::timeout(
                std::time::Duration::from_millis(40),
                self.dom.wait_for_work(),
            )
            .await;
            self.dom.render_immediate(&mut NoOpMutations);
        }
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
        self.act(|| {
            spawn(async move {
                let done = fut.await;
                *put.borrow_mut() = Some(done);
            })
        });
        for _ in 0..50 {
            self.settle().await;
            if let Some(done) = out.borrow_mut().take() {
                return done;
            }
        }
        panic!("it did not end");
    }

    /// Add `wallet` as it was stored, before any reading.
    fn add(&self, wallet: WalletRecord) -> WalletId {
        let id = wallet.id;
        self.act(|| self.session.add_contract_wallet(wallet))
            .unwrap();
        id
    }

    fn kind(&self, id: WalletId) -> WalletKind {
        self.act(|| {
            self.session
                .wallet_summaries()
                .into_iter()
                .find(|wallet| wallet.id == id)
                .and_then(|wallet| wallet.contract)
                .unwrap()
        })
    }

    fn vault_writes(&self) -> usize {
        self.kit.storage.writes(app_core::storage::VAULT_FILE)
    }
}

fn on_chain(members: &[(Pubkey, u8)], threshold: u16) -> SquadState {
    SquadState {
        threshold,
        time_lock: 0,
        transaction_index: 3,
        stale_transaction_index: 0,
        members: members
            .iter()
            .map(|(key, permissions)| SquadsMember {
                key: *key,
                permissions: *permissions,
            })
            .collect(),
        config_authority: None,
        rent_collector: None,
    }
}

#[tokio::test]
async fn every_multisig_follows_the_chain_and_a_chosen_member_that_left_stays_chosen() {
    let (a, b) = (key_a(), key_b());
    let squad = Squad::v4(&pk(40));
    let smart = Squad::smart_account(41);
    let missing = Squad::v4(&pk(42));
    let mut now = on_chain(&[(b, PERMISSION_ALL), (pk(3), PERMISSION_VOTE)], 2);
    now.time_lock = 3_600;
    now.rent_collector = Some(pk(9));
    let rpc = FakeRpc::default()
        .with_account(squad.address, multisig_account(SquadsProgram::V4, &now))
        .with_account(
            smart.address,
            multisig_account(
                SquadsProgram::SmartAccount,
                &on_chain(&[(a, PERMISSION_ALL)], 1),
            ),
        );
    let mut screen = Screen::new(rpc).await;

    // As stored: A acted, B approved with it, and A was a member.
    let mut team = WalletRecord::squads("Team", squad, vec![a, pk(2)], 1);
    team.kind.set_member_wallet(Some(screen.a));
    team.kind.set_approves_with(vec![screen.b]);
    let team = screen.add(team);
    // Added without its members, as the node did not answer: nobody acts for
    // it yet.
    let mut fresh = WalletRecord::squads("Fresh", smart, Vec::new(), 0);
    fresh
        .kind
        .set_squad_network(SquadNetwork::of(&Cluster::Devnet));
    let fresh = screen.add(fresh);
    let gone = screen.add(WalletRecord::squads("Gone", missing, vec![a], 1));
    let gone_before = screen.kind(gone);
    screen.settle().await;
    let unread = screen.vault_writes();

    screen.run(|session| refresh_quietly(session, None)).await;
    screen.settle().await;
    assert!(screen.vault_writes() > unread, "what changed is saved");

    let kind = screen.kind(team);
    assert_eq!(
        kind.squad_members(),
        vec![(b, Some(PERMISSION_ALL)), (pk(3), Some(PERMISSION_VOTE))]
    );
    let WalletKind::Squads {
        threshold,
        time_lock,
        rent_collector,
        member_wallet,
        approves_with,
        ..
    } = &kind
    else {
        panic!("a multisig");
    };
    assert_eq!(
        (*threshold, *time_lock, *rent_collector),
        (2, 3_600, Some(pk(9)))
    );
    // A is no longer a member and is still the one chosen: it is shown as
    // such, not replaced behind the person's back.
    assert_eq!(*member_wallet, Some(screen.a));
    assert_eq!(*approves_with, vec![screen.b]);
    // What it would sign says why it cannot.
    let route = screen.act(|| screen.session.route_of(team));
    assert!(route.unwrap_err().to_string().contains("is not a member"));

    // Read for the first time: the local member acts.
    let WalletKind::Squads {
        member_wallet,
        threshold,
        ..
    } = screen.kind(fresh)
    else {
        panic!("a multisig");
    };
    assert_eq!((member_wallet, threshold), (Some(screen.a), 1));

    // Not on this cluster: kept as it was.
    assert_eq!(screen.kind(gone), gone_before);

    // Read again with nothing new: the vault is not written.
    let writes = screen.vault_writes();
    screen.run(|session| refresh_quietly(session, None)).await;
    screen.settle().await;
    assert_eq!(screen.vault_writes(), writes);
}

#[tokio::test]
async fn a_node_that_does_not_answer_changes_nothing_and_says_so_when_asked() {
    let squad = Squad::v4(&pk(40));
    let down = FakeRpc {
        offline: true,
        ..FakeRpc::default()
    };
    let mut screen = Screen::new(down).await;
    let id = screen.add(WalletRecord::squads("Team", squad, vec![pk(1)], 1));
    let before = screen.kind(id);
    let writes = screen.vault_writes();
    screen.run(|session| refresh_quietly(session, None)).await;
    screen.settle().await;
    assert_eq!(screen.kind(id), before);
    assert_eq!(screen.vault_writes(), writes);

    let said = screen
        .run(|session| refresh_by_hand(session, id))
        .await
        .unwrap_err();
    assert!(said.contains("did not answer"), "{said}");
    assert_eq!(screen.kind(id), before);
}

#[tokio::test]
async fn a_refresh_by_hand_says_what_changed_or_that_nothing_did() {
    let a = key_a();
    let squad = Squad::v4(&pk(40));
    let elsewhere = Squad::v4(&pk(41));
    let rpc = FakeRpc::default().with_account(
        squad.address,
        multisig_account(
            SquadsProgram::V4,
            &on_chain(&[(a, PERMISSION_ALL), (pk(3), PERMISSION_ALL)], 2),
        ),
    );
    let mut screen = Screen::new(rpc).await;
    let id = screen.add(WalletRecord::squads("Team", squad, vec![a], 1));
    let other = screen.add(WalletRecord::squads("Other", elsewhere, vec![a], 1));
    screen.settle().await;

    let said = screen
        .run(|session| refresh_by_hand(session, id))
        .await
        .unwrap();
    assert!(
        said.starts_with("The threshold went from 1 to 2."),
        "{said}"
    );
    assert!(said.contains("became a member"), "{said}");
    screen.settle().await;
    let said = screen
        .run(|session| refresh_by_hand(session, id))
        .await
        .unwrap();
    assert_eq!(said, "Read again from Devnet. Nothing changed.");

    let said = screen
        .run(|session| refresh_by_hand(session, other))
        .await
        .unwrap_err();
    assert!(said.starts_with("This multisig is not on Devnet"), "{said}");
}

#[tokio::test]
async fn a_landed_transaction_that_names_a_multisig_reads_it_again_and_no_other() {
    let squad = Squad::v4(&pk(40));
    let other = Squad::v4(&pk(41));
    let changed = on_chain(&[(pk(1), PERMISSION_ALL), (pk(2), PERMISSION_ALL)], 2);
    let rpc = FakeRpc::default()
        .with_account(squad.address, multisig_account(SquadsProgram::V4, &changed))
        .with_account(other.address, multisig_account(SquadsProgram::V4, &changed));
    let mut screen = Screen::new(rpc).await;
    let named = screen.add(WalletRecord::squads("Team", squad, vec![pk(1)], 1));
    let unnamed = screen.add(WalletRecord::squads("Ops", other, vec![pk(1)], 1));
    let before = screen.kind(unnamed);
    screen.settle().await;

    // An executed change to Team lands: its card follows at once.
    let keys = vec![pk(9), squad.address, squad.proposal(3)];
    screen
        .run(|session| refresh_after_landing(session, keys))
        .await;
    screen.settle().await;
    let WalletKind::Squads { threshold, .. } = screen.kind(named) else {
        panic!("a multisig");
    };
    assert_eq!(threshold, 2);
    assert_eq!(screen.kind(named).squad_members().len(), 2);
    // A multisig the transaction does not name is left alone.
    assert_eq!(screen.kind(unnamed), before);
}

/// The smart account program's settings, with `count` accounts created: as
/// mainnet held them, with another count.
fn program_config(count: u128) -> RawAccount {
    let mut data = vec![0u8; 160];
    data[..8].copy_from_slice(&[0xc4, 0xd2, 0x5a, 0xe7, 0x90, 0x95, 0x8c, 0x3f]);
    data[8..24].copy_from_slice(&count.to_le_bytes());
    data[64..96].copy_from_slice(&[9; 32]);
    RawAccount {
        lamports: 1,
        data,
        owner: SquadsProgram::SmartAccount.program_id(),
        executable: false,
        rent_epoch: 0,
    }
}

/// `rpc` with the creation of `squad` landed as `wire`, holding `state`.
fn with_creation(mut rpc: FakeRpc, squad: &Squad, state: &SquadState, wire: Vec<u8>) -> FakeRpc {
    let signature = wallet_core::TxId::Signature(solana_signature::Signature::from([7; 64]));
    rpc.history.insert(
        squad.address,
        vec![wallet_core::AddressSignature {
            signature,
            slot: 5,
            block_time: None,
            err: None,
        }],
    );
    rpc.landed.insert(
        signature,
        wallet_core::LandedTx {
            slot: 5,
            block_time: None,
            wire,
            err: None,
            fee: 5_000,
            loaded_writable: Vec::new(),
            loaded_readonly: Vec::new(),
            pre_balances: Vec::new(),
            post_balances: Vec::new(),
            token_balances: Vec::new(),
            logs: Vec::new(),
        },
    );
    rpc.with_account(squad.address, multisig_account(squad.program, state))
}

#[tokio::test]
async fn a_new_smart_account_has_no_address_until_its_own_creation_landed() {
    let (a, b) = (key_a(), key_b());
    let config = SquadsProgram::SmartAccount.program_config();
    let node = || FakeRpc::default().with_account(config, program_config(43));
    let mut screen = Screen::new(node()).await;
    let creator = (screen.a, a);
    screen
        .run(move |session| {
            create_squad(
                session,
                SquadsProgram::SmartAccount,
                "Fresh".into(),
                vec![a, b],
                2,
                creator,
            )
        })
        .await
        .unwrap();
    let ours = screen
        .act(|| screen.session.forms.sign.wire.peek().clone())
        .unwrap();
    let squad = Squad::smart_account(44);
    let vault = squad.vault(0);
    let id = screen.act(|| screen.session.wallet_summaries()[2].id);
    screen.offers_nowhere(id, vault);
    // It is kept: the person can find it, and remove it.
    screen.act(|| screen.session.lock());
    screen.kit.core.unlock("pw").unwrap();
    screen.settle().await;
    assert_eq!(screen.kind(id).squad(), Some(squad));

    // A stranger took the number first, with the very members and threshold
    // asked for: whoever created it may have put anything beside them.
    let as_asked = on_chain(&[(a, PERMISSION_ALL), (b, PERMISSION_ALL)], 2);
    let program = SquadsProgram::SmartAccount;
    let theirs = wallet_flows::squads::create(&node(), program, &[a, b], 2, pk(77))
        .await
        .unwrap();
    assert_eq!(theirs.squad, squad);
    screen.move_to(
        Cluster::Devnet,
        with_creation(node(), &squad, &as_asked, theirs.wire),
    );
    let keys = vec![squad.address];
    screen.run(|session| refresh_quietly(session, None)).await;
    screen.settle().await;
    screen.offers_nowhere(id, vault);

    // Ours landed: it is a wallet, named in the address book.
    screen.move_to(
        Cluster::Devnet,
        with_creation(node(), &squad, &as_asked, ours),
    );
    screen
        .run(|session| refresh_after_landing(session, keys))
        .await;
    screen.settle().await;
    assert_eq!(screen.address(id), Some(vault));
    screen.act(|| {
        assert!(!screen.session.cannot_receive(&vault));
        assert_eq!((screen.session.book)().get(&vault).unwrap().label, "Fresh");
        assert_eq!(screen.session.route_of(id).unwrap().address, vault);
    });
}

#[tokio::test]
async fn a_smart_account_is_neither_read_nor_offered_on_another_network() {
    let (a, b) = (key_a(), key_b());
    let squad = Squad::smart_account(41);
    let vault = squad.vault(0);
    let own = on_chain(&[(a, PERMISSION_ALL), (b, PERMISSION_ALL)], 2);
    let on = |state: &SquadState| {
        FakeRpc::default().with_account(squad.address, multisig_account(squad.program, state))
    };
    let mut screen = Screen::new(on(&own)).await;
    let payer = Some(screen.a);
    screen
        .run(move |session| add_existing_squad(session, "Smart".into(), squad, payer))
        .await
        .unwrap();
    let id = screen.act(|| screen.session.wallet_summaries()[2].id);
    assert_eq!(screen.address(id), Some(vault));
    let before = screen.kind(id).squad_members();

    // The same number on mainnet is another's, who made A a member too.
    let other = on_chain(&[(pk(66), PERMISSION_ALL), (a, PERMISSION_ALL)], 1);
    screen.move_to(Cluster::MainnetBeta, on(&other));
    screen.settle().await;
    screen.offers_nowhere(id, vault);
    screen.run(|session| refresh_quietly(session, None)).await;
    let said = screen
        .run(|session| refresh_by_hand(session, id))
        .await
        .unwrap_err();
    assert!(said.contains("Devnet"), "{said}");
    screen.settle().await;
    assert_eq!(screen.kind(id).squad_members(), before);
    screen.offers_nowhere(id, vault);

    // Back on its own network, it is as it was, and what changes there is
    // taken, whoever the members are now.
    let moved_on = on_chain(&[(pk(3), PERMISSION_ALL)], 1);
    screen.move_to(Cluster::Devnet, on(&moved_on));
    screen.settle().await;
    assert_eq!(screen.address(id), Some(vault));
    screen.run(|session| refresh_quietly(session, None)).await;
    screen.settle().await;
    assert_eq!(
        screen.kind(id).squad_members(),
        vec![(pk(3), Some(PERMISSION_ALL))]
    );
}

#[tokio::test]
async fn a_smart_account_saved_with_no_network_takes_only_one_its_own_members_are_on() {
    let (a, b) = (key_a(), key_b());
    let squad = Squad::smart_account(41);
    let vault = squad.vault(0);
    let own = on_chain(&[(a, PERMISSION_ALL), (b, PERMISSION_ALL)], 2);
    let on = |state: &SquadState| {
        FakeRpc::default().with_account(squad.address, multisig_account(squad.program, state))
    };
    let stranger = on_chain(&[(pk(66), PERMISSION_ALL)], 1);
    let mut screen = Screen::new(on(&stranger)).await;
    // As 0.6.1 saved it.
    let mut wallet = WalletRecord::squads("Smart", squad, vec![], 0);
    wallet.kind.set_squad_config(&SquadConfig::from(&own));
    let id = screen.add(wallet);
    let before = screen.kind(id).squad_members();

    // The app is on another network than the one it was made on.
    screen.run(|session| refresh_quietly(session, None)).await;
    screen.settle().await;
    assert_eq!(screen.kind(id).squad_members(), before);
    screen.offers_nowhere(id, vault);
    let said = screen.run(|session| refresh_by_hand(session, id)).await;
    assert!(said.is_err(), "{said:?}");
    assert_eq!(screen.kind(id).squad_members(), before);

    // On its own it is known again, and stays there.
    screen.move_to(Cluster::Testnet, on(&own));
    screen.run(|session| refresh_quietly(session, None)).await;
    screen.settle().await;
    assert_eq!(screen.address(id), Some(vault));
    screen.move_to(Cluster::Devnet, on(&own));
    screen.settle().await;
    screen.offers_nowhere(id, vault);
}

#[tokio::test]
async fn a_smart_account_changed_since_no_network_was_kept_is_taken_when_asked() {
    let (a, b) = (key_a(), key_b());
    let squad = Squad::smart_account(41);
    let own = on_chain(&[(a, PERMISSION_ALL), (b, PERMISSION_ALL)], 2);
    let changed = on_chain(&[(a, PERMISSION_ALL), (pk(3), PERMISSION_ALL)], 2);
    let mut screen = Screen::new(
        FakeRpc::default().with_account(squad.address, multisig_account(squad.program, &changed)),
    )
    .await;
    let mut wallet = WalletRecord::squads("Smart", squad, vec![], 0);
    wallet.kind.set_squad_config(&SquadConfig::from(&own));
    let id = screen.add(wallet);
    // It may be another's that names A: the app does not take it by itself.
    screen.run(|session| refresh_quietly(session, None)).await;
    screen.settle().await;
    screen.offers_nowhere(id, squad.vault(0));
    let said = screen
        .run(|session| refresh_by_hand(session, id))
        .await
        .unwrap();
    assert!(said.contains("became a member"), "{said}");
    screen.settle().await;
    assert_eq!(screen.address(id), Some(squad.vault(0)));
}

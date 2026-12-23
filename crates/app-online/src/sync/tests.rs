//! Scheduler + balances job with a fake node and the manual clock.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use app_core::testing::{kit, settle};
use app_core::{notice_row_text, Clock, NoticeKind, Reach, TxStatus, VaultState};
use async_trait::async_trait;
use solana_hash::Hash;
use solana_pubkey::Pubkey;
use solana_signature::Signature;
use wallet_core::simulate::{SimulationReply, SimulationRequest};
use wallet_core::stake::{EpochInfo, StakeReward};
use wallet_core::{
    Cluster, DiscoveredTokenAccount, RawAccount, RpcError, SignatureStatus, SolanaRpc, TxId,
};
use wallet_flows::testing::{pk, FakeRpc};
use wallet_rpc::Activity;

use super::{
    read_after_landing, register_balances, register_tokens, start_activity_feed, ActivityEvents,
    ConnectFn, Moved, Scheduler, BALANCES_JOB, BEHIND_TRIES, BEHIND_WAIT, CURRENT_TOKENS_JOB,
    FIRST_RETRY, INITIAL_BACKOFF, MAX_BACKOFF, TOKENS_JOB,
};

fn add_contact(kit: &app_core::testing::Kit, pubkey: Pubkey) {
    kit.core.workspace_deferred("add_contact", |ws| {
        ws.book.insert_contact(pubkey, "Alice");
    });
}

/// Wraps [`FakeRpc`] and hangs on the first request until cancelled or released.
struct GateRpc {
    inner: FakeRpc,
    gate: Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
}

impl GateRpc {
    fn hanging(inner: FakeRpc) -> (Arc<Self>, tokio::sync::oneshot::Sender<()>) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        (
            Arc::new(Self {
                inner,
                gate: Mutex::new(Some(rx)),
            }),
            tx,
        )
    }

    /// Hang once; later calls fail so a post-cancel retry cannot write.
    async fn wait_gate(&self) -> Result<(), RpcError> {
        let rx = self.gate.lock().unwrap().take();
        match rx {
            Some(rx) => {
                let _ = rx.await;
                Ok(())
            }
            None => Err(RpcError::Timeout),
        }
    }
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
impl SolanaRpc for GateRpc {
    async fn get_balance(&self, pubkey: &Pubkey) -> Result<u64, RpcError> {
        self.wait_gate().await?;
        self.inner.get_balance(pubkey).await
    }

    async fn get_account(&self, pubkey: &Pubkey) -> Result<Option<RawAccount>, RpcError> {
        self.wait_gate().await?;
        self.inner.get_account(pubkey).await
    }

    async fn get_lamports(&self, pubkeys: &[Pubkey]) -> Result<Vec<Option<u64>>, RpcError> {
        self.wait_gate().await?;
        self.inner.get_lamports(pubkeys).await
    }

    async fn get_token_accounts_by_owner(
        &self,
        owner: &Pubkey,
    ) -> Result<Vec<DiscoveredTokenAccount>, RpcError> {
        self.wait_gate().await?;
        self.inner.get_token_accounts_by_owner(owner).await
    }

    async fn get_program_accounts(
        &self,
        program: &Pubkey,
        data_size: u64,
        offset: usize,
        address: &Pubkey,
    ) -> Result<Vec<(Pubkey, RawAccount)>, RpcError> {
        self.wait_gate().await?;
        self.inner
            .get_program_accounts(program, data_size, offset, address)
            .await
    }

    async fn get_latest_blockhash(&self) -> Result<Hash, RpcError> {
        self.wait_gate().await?;
        self.inner.get_latest_blockhash().await
    }

    async fn get_latest_blockhash_with_height(&self) -> Result<(Hash, u64), RpcError> {
        self.wait_gate().await?;
        self.inner.get_latest_blockhash_with_height().await
    }

    async fn get_block_height(&self) -> Result<u64, RpcError> {
        self.wait_gate().await?;
        self.inner.get_block_height().await
    }

    async fn is_blockhash_valid(&self, blockhash: &Hash) -> Result<bool, RpcError> {
        self.wait_gate().await?;
        self.inner.is_blockhash_valid(blockhash).await
    }

    async fn send_transaction(&self, wire: &[u8]) -> Result<TxId, RpcError> {
        self.wait_gate().await?;
        self.inner.send_transaction(wire).await
    }

    async fn get_signature_statuses(
        &self,
        signatures: &[TxId],
    ) -> Result<Vec<Option<SignatureStatus>>, RpcError> {
        self.wait_gate().await?;
        self.inner.get_signature_statuses(signatures).await
    }

    async fn simulate(&self, request: &SimulationRequest) -> Result<SimulationReply, RpcError> {
        self.wait_gate().await?;
        self.inner.simulate(request).await
    }

    async fn get_epoch_info(&self) -> Result<EpochInfo, RpcError> {
        self.wait_gate().await?;
        self.inner.get_epoch_info().await
    }

    async fn get_rent_exemption(&self, data_len: usize) -> Result<u64, RpcError> {
        self.wait_gate().await?;
        self.inner.get_rent_exemption(data_len).await
    }

    async fn get_stake_minimum_delegation(&self) -> Result<u64, RpcError> {
        self.wait_gate().await?;
        self.inner.get_stake_minimum_delegation().await
    }

    async fn get_stake_rewards(
        &self,
        accounts: &[Pubkey],
        epoch: u64,
    ) -> Result<Vec<StakeReward>, RpcError> {
        self.wait_gate().await?;
        self.inner.get_stake_rewards(accounts, epoch).await
    }
}

fn balances_scheduler(kit: &app_core::testing::Kit, rpc: Arc<dyn SolanaRpc>) -> Scheduler {
    let scheduler = Scheduler::new(kit.core.public());
    let rpc_c = rpc.clone();
    register_balances(
        &scheduler,
        Arc::new(move || Ok(rpc_c.clone())),
        Moved::default(),
    );
    scheduler.start();
    scheduler
}

#[tokio::test]
async fn backoff_doubles_and_resets() {
    let kit = kit();
    add_contact(&kit, pk(1));

    let fail = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let fail_c = fail.clone();
    // Dynamic offline flag via a thin wrapper.
    let rpc: Arc<dyn SolanaRpc> = Arc::new(FailToggleRpc {
        fail: fail_c,
        inner: FakeRpc::default().with_balance(pk(1), 42),
    });

    let scheduler = balances_scheduler(&kit, rpc);
    settle().await;

    scheduler.kick(BALANCES_JOB);
    settle().await;

    let mut expected = INITIAL_BACKOFF;
    for _ in 0..9 {
        let job = kit
            .core
            .slices()
            .sync
            .get()
            .job(BALANCES_JOB)
            .unwrap()
            .clone();
        assert!(job.last_error.is_some(), "expected error while node fails");
        let wait_ms = job.next_run_ms.unwrap().saturating_sub(kit.clock.now_ms());
        assert_eq!(wait_ms, expected.as_millis() as u64);
        kit.clock.advance(expected);
        settle().await;
        expected = (expected.saturating_mul(2)).min(MAX_BACKOFF);
    }

    let wait_ms = kit
        .core
        .slices()
        .sync
        .get()
        .job(BALANCES_JOB)
        .unwrap()
        .next_run_ms
        .unwrap()
        .saturating_sub(kit.clock.now_ms());
    assert_eq!(wait_ms, 300_000);

    fail.store(false, Ordering::SeqCst);
    kit.clock.advance(MAX_BACKOFF);
    settle().await;

    let job = kit
        .core
        .slices()
        .sync
        .get()
        .job(BALANCES_JOB)
        .unwrap()
        .clone();
    assert!(job.last_error.is_none());
    assert!(job.last_success_ms.is_some());
    assert_eq!(
        job.next_run_ms.unwrap().saturating_sub(kit.clock.now_ms()),
        30_000
    );
    assert_eq!(
        kit.core.slices().book.get().get(&pk(1)).unwrap().lamports,
        Some(42)
    );
}

#[tokio::test]
async fn sync_failed_notice_once_until_success() {
    let kit = kit();
    add_contact(&kit, pk(1));

    let fail = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let fail_c = fail.clone();
    let rpc: Arc<dyn SolanaRpc> = Arc::new(FailToggleRpc {
        fail: fail_c,
        inner: FakeRpc::default().with_balance(pk(1), 7),
    });

    let scheduler = balances_scheduler(&kit, rpc);
    settle().await;
    scheduler.kick(BALANCES_JOB);
    settle().await;

    let notices = kit.core.slices().notices.get();
    assert_eq!(notices.len(), 1);
    match &notices.items()[0].kind {
        NoticeKind::SyncFailed { job, error } => {
            assert_eq!(job, BALANCES_JOB);
            assert!(!error.is_empty());
            assert!(notice_row_text(&notices.items()[0]).contains("Sync failed · balances:"));
        }
        other => panic!("expected SyncFailed, got {other:?}"),
    }

    // More failures before success must not push another notice.
    let wait = kit
        .core
        .slices()
        .sync
        .get()
        .job(BALANCES_JOB)
        .unwrap()
        .next_run_ms
        .unwrap()
        .saturating_sub(kit.clock.now_ms());
    kit.clock.advance(std::time::Duration::from_millis(wait));
    settle().await;
    assert_eq!(kit.core.slices().notices.get().len(), 1);

    fail.store(false, Ordering::SeqCst);
    let wait = kit
        .core
        .slices()
        .sync
        .get()
        .job(BALANCES_JOB)
        .unwrap()
        .next_run_ms
        .unwrap()
        .saturating_sub(kit.clock.now_ms());
    kit.clock.advance(std::time::Duration::from_millis(wait));
    settle().await;
    assert!(kit
        .core
        .slices()
        .sync
        .get()
        .job(BALANCES_JOB)
        .unwrap()
        .last_error
        .is_none());

    // After success, a new failure may push again.
    fail.store(true, Ordering::SeqCst);
    scheduler.kick(BALANCES_JOB);
    settle().await;
    assert_eq!(kit.core.slices().notices.get().len(), 2);
}

struct FailToggleRpc {
    fail: Arc<std::sync::atomic::AtomicBool>,
    inner: FakeRpc,
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
impl SolanaRpc for FailToggleRpc {
    async fn get_balance(&self, pubkey: &Pubkey) -> Result<u64, RpcError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(RpcError::Timeout);
        }
        self.inner.get_balance(pubkey).await
    }

    async fn get_account(&self, pubkey: &Pubkey) -> Result<Option<RawAccount>, RpcError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(RpcError::Timeout);
        }
        self.inner.get_account(pubkey).await
    }

    async fn get_lamports(&self, pubkeys: &[Pubkey]) -> Result<Vec<Option<u64>>, RpcError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(RpcError::Timeout);
        }
        self.inner.get_lamports(pubkeys).await
    }

    async fn get_token_accounts_by_owner(
        &self,
        owner: &Pubkey,
    ) -> Result<Vec<DiscoveredTokenAccount>, RpcError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(RpcError::Timeout);
        }
        self.inner.get_token_accounts_by_owner(owner).await
    }

    async fn get_program_accounts(
        &self,
        program: &Pubkey,
        data_size: u64,
        offset: usize,
        address: &Pubkey,
    ) -> Result<Vec<(Pubkey, RawAccount)>, RpcError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(RpcError::Timeout);
        }
        self.inner
            .get_program_accounts(program, data_size, offset, address)
            .await
    }

    async fn get_latest_blockhash(&self) -> Result<Hash, RpcError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(RpcError::Timeout);
        }
        self.inner.get_latest_blockhash().await
    }

    async fn get_latest_blockhash_with_height(&self) -> Result<(Hash, u64), RpcError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(RpcError::Timeout);
        }
        self.inner.get_latest_blockhash_with_height().await
    }

    async fn get_block_height(&self) -> Result<u64, RpcError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(RpcError::Timeout);
        }
        self.inner.get_block_height().await
    }

    async fn is_blockhash_valid(&self, blockhash: &Hash) -> Result<bool, RpcError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(RpcError::Timeout);
        }
        self.inner.is_blockhash_valid(blockhash).await
    }

    async fn send_transaction(&self, wire: &[u8]) -> Result<TxId, RpcError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(RpcError::Timeout);
        }
        self.inner.send_transaction(wire).await
    }

    async fn get_signature_statuses(
        &self,
        signatures: &[TxId],
    ) -> Result<Vec<Option<SignatureStatus>>, RpcError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(RpcError::Timeout);
        }
        self.inner.get_signature_statuses(signatures).await
    }

    async fn simulate(&self, request: &SimulationRequest) -> Result<SimulationReply, RpcError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(RpcError::Timeout);
        }
        self.inner.simulate(request).await
    }

    async fn get_epoch_info(&self) -> Result<EpochInfo, RpcError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(RpcError::Timeout);
        }
        self.inner.get_epoch_info().await
    }

    async fn get_rent_exemption(&self, data_len: usize) -> Result<u64, RpcError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(RpcError::Timeout);
        }
        self.inner.get_rent_exemption(data_len).await
    }

    async fn get_stake_minimum_delegation(&self) -> Result<u64, RpcError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(RpcError::Timeout);
        }
        self.inner.get_stake_minimum_delegation().await
    }

    async fn get_stake_rewards(
        &self,
        accounts: &[Pubkey],
        epoch: u64,
    ) -> Result<Vec<StakeReward>, RpcError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(RpcError::Timeout);
        }
        self.inner.get_stake_rewards(accounts, epoch).await
    }
}

#[tokio::test]
async fn cluster_switch_cancels_run() {
    let kit = kit();
    add_contact(&kit, pk(1));

    let (rpc, _release) = GateRpc::hanging(FakeRpc::default().with_balance(pk(1), 99));
    let scheduler = balances_scheduler(&kit, rpc);
    settle().await;

    let scheduler_c = scheduler.clone();
    let blocked = tokio::spawn(async move { scheduler_c.run_now(BALANCES_JOB).await });
    settle().await;

    kit.core.workspace_deferred("switch", |ws| {
        ws.use_cluster(Cluster::MainnetBeta);
    });
    settle().await;

    let result = blocked.await.unwrap();
    assert!(result.is_err());
    // Nothing the cancelled run fetched was written.
    assert_eq!(
        kit.core.slices().book.get().get(&pk(1)).unwrap().lamports,
        None
    );
}

#[tokio::test]
async fn runs_while_locked() {
    let kit = kit();
    add_contact(&kit, pk(1));
    assert_ne!(*kit.core.slices().vault.get(), VaultState::Unlocked);

    let rpc: Arc<dyn SolanaRpc> = Arc::new(FakeRpc::default().with_balance(pk(1), 7));
    let scheduler = balances_scheduler(&kit, rpc);
    settle().await;

    let result = scheduler.run_now(BALANCES_JOB).await;
    settle().await;
    assert!(result.is_ok());
    assert_eq!(
        kit.core.slices().book.get().get(&pk(1)).unwrap().lamports,
        Some(7)
    );
}

#[tokio::test]
async fn run_now_skips_wait() {
    let kit = kit();
    add_contact(&kit, pk(1));

    let rpc: Arc<dyn SolanaRpc> = Arc::new(FakeRpc::default().with_balance(pk(1), 3));
    let scheduler = balances_scheduler(&kit, rpc);
    settle().await;

    // Interval is 30s; without advancing the clock, run_now still completes.
    let result = scheduler.run_now(BALANCES_JOB).await.unwrap();
    assert_eq!(
        result.note.as_deref(),
        Some("Refreshed 1 owners, 0 token accounts.")
    );
    assert_eq!(
        kit.core.slices().book.get().get(&pk(1)).unwrap().lamports,
        Some(3)
    );
}

#[tokio::test]
async fn run_now_survives_a_network_change_before_it_starts() {
    // `select!` picks among ready branches at random, so repeat the race.
    for _ in 0..20 {
        let kit = kit();
        add_contact(&kit, pk(1));

        let rpc: Arc<dyn SolanaRpc> = Arc::new(FakeRpc::default().with_balance(pk(1), 5));
        let scheduler = balances_scheduler(&kit, rpc);
        settle().await;

        let scheduler_c = scheduler.clone();
        let asked = tokio::spawn(async move { scheduler_c.run_now(BALANCES_JOB).await });
        kit.core.workspace_deferred("switch", |ws| {
            ws.use_cluster(Cluster::MainnetBeta);
        });
        settle().await;

        let result = asked.await.unwrap();
        assert!(result.is_ok(), "{:?}", result.err());
    }
}

fn add_wallet(kit: &app_core::testing::Kit, pubkey: Pubkey) {
    kit.core
        .enroll(
            "add_wallet",
            |data| data.add_offline_wallet("Wallet", pubkey, None),
            |book, _| wallet_core::name_offline_wallet(book, pubkey, "Wallet"),
        )
        .unwrap();
}

fn wait_of(kit: &app_core::testing::Kit, job: &str) -> u64 {
    kit.core
        .slices()
        .sync
        .get()
        .job(job)
        .unwrap()
        .next_run_ms
        .unwrap()
        .saturating_sub(kit.clock.now_ms())
}

type Opened = Arc<
    Mutex<
        Vec<(
            String,
            Vec<Pubkey>,
            futures::channel::mpsc::UnboundedSender<Activity>,
        )>,
    >,
>;

/// A WebSocket that opens at once and passes on what the test sends.
fn fake_feed() -> (ConnectFn, Opened) {
    let opened: Opened = Arc::default();
    let kept = opened.clone();
    let connect: ConnectFn = Arc::new(move |url, addresses| {
        let (tx, rx) = futures::channel::mpsc::unbounded();
        kept.lock().unwrap().push((url, addresses, tx));
        Box::pin(async move { Ok(Box::pin(rx) as ActivityEvents) })
    });
    (connect, opened)
}

fn activity(address: Pubkey) -> Activity {
    landed(address, 0)
}

fn landed(address: Pubkey, slot: u64) -> Activity {
    Activity::Transaction {
        address,
        signature: Signature::from([7; 64]).to_string(),
        failed: false,
        slot,
    }
}

fn lamports_of(kit: &app_core::testing::Kit, address: Pubkey) -> Option<u64> {
    kit.core.slices().book.get().get(&address).unwrap().lamports
}

/// One wallet at `pk(1)`, the balances job over `rpc` and the feed over a
/// fake WebSocket.
fn feed_kit(rpc: Arc<FakeRpc>) -> (app_core::testing::Kit, Scheduler, Moved, Opened) {
    let kit = kit();
    kit.core.create_vault("password").unwrap();
    add_wallet(&kit, pk(1));
    let scheduler = Scheduler::new(kit.core.public());
    let moved = Moved::default();
    let shared: Arc<dyn SolanaRpc> = rpc;
    register_balances(
        &scheduler,
        Arc::new(move || Ok(shared.clone())),
        moved.clone(),
    );
    scheduler.start();
    let (connect, opened) = fake_feed();
    start_activity_feed(kit.core.public(), scheduler.clone(), moved.clone(), connect);
    (kit, scheduler, moved, opened)
}

fn push(opened: &Opened, activity: Activity) {
    opened.lock().unwrap()[0]
        .2
        .unbounded_send(activity)
        .unwrap();
}

#[tokio::test]
async fn a_pushed_balance_is_shown_without_asking_the_node() {
    let rpc = Arc::new(FakeRpc::default());
    let (kit, _scheduler, _moved, opened) = feed_kit(rpc.clone());
    settle().await;

    push(
        &opened,
        Activity::Balance {
            address: pk(1),
            lamports: 42,
            slot: 10,
        },
    );
    settle().await;
    assert_eq!(lamports_of(&kit, pk(1)), Some(42));
    assert_eq!(rpc.asked(), 0);
}

#[tokio::test]
async fn a_read_waits_for_a_node_that_has_seen_the_transaction() {
    let rpc = Arc::new(FakeRpc::default().with_balance(pk(1), 5));
    rpc.slot.store(9, Ordering::Relaxed);
    let (kit, _scheduler, _moved, opened) = feed_kit(rpc.clone());
    settle().await;

    push(&opened, landed(pk(1), 10));
    settle().await;
    assert_eq!(*rpc.since.lock().unwrap(), vec![10], "the node is behind");
    assert_eq!(lamports_of(&kit, pk(1)), None);

    rpc.slot.store(10, Ordering::Relaxed);
    kit.clock.advance(BEHIND_WAIT);
    settle().await;
    assert_eq!(lamports_of(&kit, pk(1)), Some(5));
    assert_eq!(
        *rpc.since.lock().unwrap(),
        vec![10, 10, 10],
        "balances, then the wallet's tokens, from a node that has seen it"
    );
}

#[tokio::test]
async fn a_read_older_than_a_pushed_balance_does_not_hide_it() {
    let rpc = Arc::new(FakeRpc::default().with_balance(pk(1), 5));
    rpc.slot.store(8, Ordering::Relaxed);
    let (kit, _scheduler, _moved, opened) = feed_kit(rpc.clone());
    settle().await;

    push(
        &opened,
        Activity::Balance {
            address: pk(1),
            lamports: 42,
            slot: 10,
        },
    );
    push(&opened, landed(pk(1), 10));
    settle().await;
    for _ in 0..BEHIND_TRIES {
        kit.clock.advance(BEHIND_WAIT);
        settle().await;
    }
    let asked = rpc.since.lock().unwrap().clone();
    assert_eq!(asked[..BEHIND_TRIES as usize], [10; BEHIND_TRIES as usize]);
    assert_eq!(
        asked[BEHIND_TRIES as usize], 0,
        "a node that stays behind is read from as it is"
    );
    assert_eq!(
        lamports_of(&kit, pk(1)),
        Some(42),
        "what it read at slot 8 is older than the balance pushed at 10"
    );
}

#[tokio::test]
async fn a_landed_transaction_reads_the_wallet_in_use_on_its_cluster() {
    let rpc = Arc::new(FakeRpc::default().with_balance(pk(1), 5));
    let (kit, scheduler, moved, _opened) = feed_kit(rpc.clone());
    settle().await;
    let on_landed = read_after_landing(kit.core.public(), scheduler, moved);

    on_landed(&Cluster::MainnetBeta, Some(12));
    settle().await;
    assert_eq!(rpc.asked(), 0, "another cluster's transaction");

    on_landed(&Cluster::Devnet, Some(12));
    settle().await;
    assert_eq!(lamports_of(&kit, pk(1)), Some(5));
    assert_eq!(
        *rpc.since.lock().unwrap(),
        vec![12, 12],
        "balances, then the tokens of the wallet in use"
    );
}

#[tokio::test]
async fn a_transaction_on_the_feed_reads_balances_and_that_wallets_tokens() {
    let kit = kit();
    kit.core.create_vault("password").unwrap();
    add_wallet(&kit, pk(1));
    add_contact(&kit, pk(2));

    let rpc = Arc::new(FakeRpc::default().with_balance(pk(1), 5));
    let scheduler = Scheduler::new(kit.core.public());
    let moved = Moved::default();
    let shared: Arc<dyn SolanaRpc> = rpc.clone();
    register_balances(
        &scheduler,
        Arc::new(move || Ok(shared.clone())),
        moved.clone(),
    );
    scheduler.start();
    let (connect, opened) = fake_feed();
    start_activity_feed(kit.core.public(), scheduler.clone(), moved, connect);
    settle().await;

    {
        let opened = opened.lock().unwrap();
        assert_eq!(opened.len(), 1);
        assert_eq!(opened[0].0, Cluster::Devnet.ws_url());
        assert_eq!(opened[0].1, vec![pk(1)], "only wallets are watched");
    }
    // While the feed is up, balances are read only now and then.
    assert_eq!(wait_of(&kit, BALANCES_JOB), 300_000);
    assert_eq!(rpc.asked(), 0);

    opened.lock().unwrap()[0]
        .2
        .unbounded_send(activity(pk(1)))
        .unwrap();
    settle().await;
    // One request for every balance, one for the moved wallet's tokens.
    assert_eq!(rpc.asked(), 2);
    assert_eq!(
        kit.core.slices().book.get().get(&pk(1)).unwrap().lamports,
        Some(5)
    );
}

#[tokio::test]
async fn a_dropped_feed_falls_back_to_polling_and_catches_up_when_back() {
    let kit = kit();
    kit.core.create_vault("password").unwrap();
    add_wallet(&kit, pk(1));

    let rpc = Arc::new(FakeRpc::default());
    let scheduler = Scheduler::new(kit.core.public());
    let moved = Moved::default();
    let shared: Arc<dyn SolanaRpc> = rpc.clone();
    register_balances(
        &scheduler,
        Arc::new(move || Ok(shared.clone())),
        moved.clone(),
    );
    scheduler.start();
    let (connect, opened) = fake_feed();
    start_activity_feed(kit.core.public(), scheduler.clone(), moved, connect);
    settle().await;
    assert_eq!(wait_of(&kit, BALANCES_JOB), 300_000);

    // The connection drops.
    opened.lock().unwrap().clear();
    settle().await;
    assert_eq!(wait_of(&kit, BALANCES_JOB), 30_000);
    assert_eq!(rpc.asked(), 0);

    kit.clock.advance(FIRST_RETRY);
    settle().await;
    assert_eq!(opened.lock().unwrap().len(), 1, "connected again");
    assert_eq!(wait_of(&kit, BALANCES_JOB), 300_000);
    assert_eq!(rpc.asked(), 1, "balances read once for what was missed");
}

#[tokio::test]
async fn the_feed_follows_the_wallets() {
    let kit = kit();
    kit.core.create_vault("password").unwrap();

    let scheduler = Scheduler::new(kit.core.public());
    let rpc: Arc<dyn SolanaRpc> = Arc::new(FakeRpc::default());
    register_balances(
        &scheduler,
        Arc::new(move || Ok(rpc.clone())),
        Moved::default(),
    );
    scheduler.start();
    let (connect, opened) = fake_feed();
    start_activity_feed(
        kit.core.public(),
        scheduler.clone(),
        Moved::default(),
        connect,
    );
    settle().await;
    assert!(
        opened.lock().unwrap().is_empty(),
        "no wallet, no connection"
    );

    add_wallet(&kit, pk(1));
    settle().await;
    add_wallet(&kit, pk(2));
    settle().await;
    let opened = opened.lock().unwrap();
    assert_eq!(opened.len(), 2);
    assert_eq!(opened[1].1, vec![pk(1), pk(2)]);
    assert!(opened[0].2.is_closed(), "the old connection was dropped");
}

#[tokio::test]
async fn tokens_are_read_for_the_wallet_in_use_apart_from_the_rest() {
    let kit = kit();
    kit.core.create_vault("password").unwrap();
    add_wallet(&kit, pk(1));
    add_wallet(&kit, pk(2));
    add_contact(&kit, pk(3));

    let rpc = Arc::new(FakeRpc::default());
    let scheduler = Scheduler::new(kit.core.public());
    let shared: Arc<dyn SolanaRpc> = rpc.clone();
    register_tokens(&scheduler, Arc::new(move || Ok(shared.clone())));
    scheduler.start();
    settle().await;
    assert_eq!(wait_of(&kit, CURRENT_TOKENS_JOB), 15_000);
    assert_eq!(wait_of(&kit, TOKENS_JOB), 30_000);

    scheduler.run_now(CURRENT_TOKENS_JOB).await.unwrap();
    assert_eq!(rpc.asked(), 1, "the first wallet is the one in use");
    scheduler.run_now(TOKENS_JOB).await.unwrap();
    assert_eq!(rpc.asked(), 3, "the other wallet and the contact");
}

/// Prices every mint asked at one dollar.
struct DollarSource;

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
impl wallet_core::portfolio::MarketSource for DollarSource {
    async fn quotes(
        &self,
        mints: &[Pubkey],
    ) -> Result<
        Vec<(Pubkey, Option<wallet_core::portfolio::MarketQuote>)>,
        wallet_core::portfolio::MarketError,
    > {
        Ok(mints
            .iter()
            .map(|mint| {
                (
                    *mint,
                    Some(wallet_core::portfolio::MarketQuote {
                        price_usd: Some(1.0),
                        ..Default::default()
                    }),
                )
            })
            .collect())
    }

    async fn groups(
        &self,
    ) -> Result<
        Vec<(Pubkey, wallet_core::portfolio::AssetGroup)>,
        wallet_core::portfolio::MarketError,
    > {
        Ok(Vec::new())
    }

    async fn check(
        &self,
        _mint: &Pubkey,
    ) -> Result<wallet_core::portfolio::TokenCheck, wallet_core::portfolio::MarketError> {
        Ok(Default::default())
    }
}

fn prices_kit(cluster: Cluster, watched: bool) -> app_core::testing::Kit {
    let kit = kit();
    kit.core.workspace_deferred("setup", |ws| {
        ws.cluster = cluster;
        ws.tokens_api_key = Some("test-key".into());
        ws.book.insert_contact(pk(1), "Alice");
        ws.book.get_mut(&pk(1)).unwrap().watched = watched;
    });
    kit.core.holdings_deferred("setup", |holdings| {
        holdings.replace_owners(
            &[pk(1)],
            &[DiscoveredTokenAccount {
                pubkey: pk(2),
                owner: pk(1),
                mint: pk(9),
                amount: 5,
                decimals: 0,
            }],
        );
    });
    kit
}

async fn run_prices_once(kit: &app_core::testing::Kit) -> super::JobResult {
    let scheduler = Scheduler::new(kit.core.public());
    super::register_prices_with(&scheduler, Arc::new(|_key| Arc::new(DollarSource)));
    scheduler.start();
    settle().await;
    scheduler.run_now(super::PRICES_JOB).await
}

#[tokio::test]
async fn prices_land_in_the_holdings_cache_for_watched_addresses() {
    let kit = prices_kit(Cluster::MainnetBeta, true);
    run_prices_once(&kit).await.unwrap();
    settle().await;
    let holdings = kit.core.slices().holdings.get();
    assert!(holdings.market.quote(&pk(9)).is_some());
    assert!(holdings
        .market
        .quote(&wallet_core::portfolio::WRAPPED_SOL_MINT)
        .is_some());
}

#[tokio::test]
async fn an_address_that_is_not_watched_sends_no_mint() {
    let kit = prices_kit(Cluster::MainnetBeta, false);
    run_prices_once(&kit).await.unwrap();
    settle().await;
    let holdings = kit.core.slices().holdings.get();
    assert!(holdings.market.quote(&pk(9)).is_none());
}

#[tokio::test]
async fn prices_wait_for_mainnet() {
    let kit = prices_kit(Cluster::Devnet, true);
    let ok = run_prices_once(&kit).await.unwrap();
    assert!(ok.note.unwrap().contains("mainnet"));
    assert!(kit.core.slices().holdings.get().market.quotes.is_empty());
}

// ---- Token logos.

/// Prices every mint asked, names a logo for each, and answers every logo
/// download with `answer`, after `gate` lets it when there is one. Counts
/// the downloads.
struct LogoSource {
    answer: wallet_core::portfolio::LogoFetch,
    asked: Mutex<Vec<String>>,
    gate: Option<Arc<tokio::sync::Notify>>,
}

impl LogoSource {
    fn answering(answer: wallet_core::portfolio::LogoFetch) -> Arc<Self> {
        Arc::new(Self {
            answer,
            asked: Mutex::new(Vec::new()),
            gate: None,
        })
    }

    fn asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

fn logo_url(mint: &Pubkey) -> String {
    format!("https://logos.example/{mint}.png")
}

const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

fn png() -> wallet_core::portfolio::LogoFetch {
    wallet_core::portfolio::LogoFetch::Image {
        kind: wallet_core::portfolio::LogoKind::Png,
        bytes: PNG.to_vec(),
    }
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
impl wallet_core::portfolio::MarketSource for LogoSource {
    async fn quotes(
        &self,
        mints: &[Pubkey],
    ) -> Result<
        Vec<(Pubkey, Option<wallet_core::portfolio::MarketQuote>)>,
        wallet_core::portfolio::MarketError,
    > {
        Ok(mints
            .iter()
            .map(|mint| {
                (
                    *mint,
                    Some(wallet_core::portfolio::MarketQuote {
                        price_usd: Some(1.0),
                        logo_uri: Some(logo_url(mint)),
                        ..Default::default()
                    }),
                )
            })
            .collect())
    }

    async fn groups(
        &self,
    ) -> Result<
        Vec<(Pubkey, wallet_core::portfolio::AssetGroup)>,
        wallet_core::portfolio::MarketError,
    > {
        Ok(Vec::new())
    }

    async fn check(
        &self,
        _mint: &Pubkey,
    ) -> Result<wallet_core::portfolio::TokenCheck, wallet_core::portfolio::MarketError> {
        Ok(Default::default())
    }

    async fn logo(&self, url: &str) -> wallet_core::portfolio::LogoFetch {
        self.asked.lock().unwrap().push(url.to_string());
        if let Some(gate) = &self.gate {
            gate.notified().await;
        }
        self.answer.clone()
    }
}

fn logos_scheduler(kit: &app_core::testing::Kit, source: Arc<LogoSource>) -> Scheduler {
    let scheduler = Scheduler::new(kit.core.public());
    super::register_prices_with(
        &scheduler,
        Arc::new(move |_key| source.clone() as Arc<dyn wallet_core::portfolio::MarketSource>),
    );
    scheduler.start();
    scheduler
}

fn logo_of(
    kit: &app_core::testing::Kit,
    mint: &Pubkey,
) -> Option<wallet_core::portfolio::LogoState> {
    kit.core.slices().holdings.get().market.logo(mint)
}

#[tokio::test]
async fn a_logo_is_downloaded_once_and_kept_on_disk() {
    let kit = prices_kit(Cluster::MainnetBeta, true);
    let source = LogoSource::answering(png());
    let scheduler = logos_scheduler(&kit, source.clone());
    settle().await;
    scheduler.run_now(super::PRICES_JOB).await.unwrap();
    settle().await;
    // Wrapped SOL and the token held.
    assert_eq!(source.asked(), 2);
    let sol = wallet_core::portfolio::WRAPPED_SOL_MINT;
    assert_eq!(
        *source.asked.lock().unwrap(),
        [logo_url(&sol), logo_url(&pk(9))]
    );
    let kept = Some(wallet_core::portfolio::LogoState::Kept {
        kind: wallet_core::portfolio::LogoKind::Png,
    });
    for mint in [sol, pk(9)] {
        assert_eq!(logo_of(&kit, &mint), kept);
        assert_eq!(
            kit.storage.read(&format!("logos/{mint}.png")).as_deref(),
            Some(PNG)
        );
    }

    // Prices are asked again later, naming the same logos: none is
    // downloaded again.
    kit.clock.advance(std::time::Duration::from_secs(120));
    scheduler.run_now(super::PRICES_JOB).await.unwrap();
    settle().await;
    assert_eq!(source.asked(), 2);
}

#[tokio::test]
async fn an_unusable_logo_is_recorded_and_not_asked_again() {
    let kit = prices_kit(Cluster::MainnetBeta, true);
    let source = LogoSource::answering(wallet_core::portfolio::LogoFetch::Unusable);
    let scheduler = logos_scheduler(&kit, source.clone());
    settle().await;
    scheduler.run_now(super::PRICES_JOB).await.unwrap();
    settle().await;
    assert_eq!(source.asked(), 2);
    assert_eq!(
        logo_of(&kit, &pk(9)),
        Some(wallet_core::portfolio::LogoState::Nothing)
    );
    assert!(kit.storage.read(&format!("logos/{}.png", pk(9))).is_none());
    scheduler.run_now(super::PRICES_JOB).await.unwrap();
    settle().await;
    assert_eq!(source.asked(), 2);
}

#[tokio::test]
async fn an_unreachable_logo_is_tried_once_more_on_a_later_run() {
    let kit = prices_kit(Cluster::MainnetBeta, true);
    let source = LogoSource::answering(wallet_core::portfolio::LogoFetch::Unreachable);
    let scheduler = logos_scheduler(&kit, source.clone());
    settle().await;
    // A logo that cannot be reached does not fail the job.
    scheduler.run_now(super::PRICES_JOB).await.unwrap();
    settle().await;
    assert_eq!(source.asked(), 2);
    assert_eq!(logo_of(&kit, &pk(9)), None);
    scheduler.run_now(super::PRICES_JOB).await.unwrap();
    settle().await;
    assert_eq!(source.asked(), 4);
    // Twice is enough while the app runs.
    scheduler.run_now(super::PRICES_JOB).await.unwrap();
    settle().await;
    assert_eq!(source.asked(), 4);
    assert_eq!(logo_of(&kit, &pk(9)), None);
}

#[tokio::test]
async fn prices_land_before_any_logo_does() {
    let kit = prices_kit(Cluster::MainnetBeta, true);
    let gate = Arc::new(tokio::sync::Notify::new());
    let source = Arc::new(LogoSource {
        answer: png(),
        asked: Mutex::new(Vec::new()),
        gate: Some(gate.clone()),
    });
    let scheduler = logos_scheduler(&kit, source.clone());
    settle().await;
    let run = tokio::spawn({
        let scheduler = scheduler.clone();
        async move { scheduler.run_now(super::PRICES_JOB).await }
    });
    settle().await;
    // The first logo is still on its way, and the prices are in already.
    assert_eq!(source.asked(), 1);
    assert!(!run.is_finished());
    assert!(kit
        .core
        .slices()
        .holdings
        .get()
        .market
        .quote(&pk(9))
        .is_some());
    assert_eq!(
        logo_of(&kit, &wallet_core::portfolio::WRAPPED_SOL_MINT),
        None
    );
    gate.notify_one();
    settle().await;
    gate.notify_one();
    run.await.unwrap().unwrap();
    settle().await;
    assert!(logo_of(&kit, &pk(9)).is_some());
}

// ---- Pacing the token accounts.

fn tokens_scheduler(kit: &app_core::testing::Kit, rpc: Arc<FakeRpc>) -> Scheduler {
    let scheduler = Scheduler::new(kit.core.public());
    register_tokens(
        &scheduler,
        Arc::new(move || Ok(rpc.clone() as Arc<dyn SolanaRpc>)),
    );
    scheduler.start();
    scheduler
}

fn holds_tokens_of(kit: &app_core::testing::Kit, owner: Pubkey) -> bool {
    !kit.core
        .slices()
        .holdings
        .get()
        .page(&owner, 0, 1)
        .is_empty()
}

fn token_of(owner: Pubkey) -> wallet_core::DiscoveredTokenAccount {
    wallet_core::DiscoveredTokenAccount {
        pubkey: Pubkey::new_unique(),
        owner,
        mint: Pubkey::new_unique(),
        amount: 1,
        decimals: 0,
    }
}

/// `contacts` in the book, each holding one token account.
fn book_of(kit: &app_core::testing::Kit, contacts: u8) -> (Vec<Pubkey>, FakeRpc) {
    let owners: Vec<Pubkey> = (1..=contacts).map(pk).collect();
    let mut rpc = FakeRpc::default();
    for owner in &owners {
        add_contact(kit, *owner);
        rpc.tokens.insert(*owner, vec![token_of(*owner)]);
    }
    (owners, rpc)
}

#[tokio::test]
async fn a_big_book_is_read_a_part_at_a_time_and_all_of_it_comes_around() {
    let kit = kit();
    let (owners, rpc) = book_of(&kit, 60);
    let rpc = Arc::new(rpc);
    let scheduler = tokens_scheduler(&kit, rpc.clone());
    settle().await;

    scheduler.run_now(TOKENS_JOB).await.unwrap();
    settle().await;
    // No more than one turn's worth was asked for.
    assert_eq!(rpc.asked(), wallet_flows::refresh::TOKENS_PER_TURN);
    let read = owners
        .iter()
        .filter(|owner| holds_tokens_of(&kit, **owner))
        .count();
    assert_eq!(read, wallet_flows::refresh::TOKENS_PER_TURN);

    scheduler.run_now(TOKENS_JOB).await.unwrap();
    scheduler.run_now(TOKENS_JOB).await.unwrap();
    settle().await;
    assert!(owners.iter().all(|owner| holds_tokens_of(&kit, *owner)));
}

#[tokio::test]
async fn a_node_that_says_it_is_asked_too_often_stops_the_read_and_what_it_gave_is_kept() {
    let kit = kit();
    let (owners, mut rpc) = book_of(&kit, 10);
    rpc.tokens_stop_after = Some((3, RpcError::RateLimited));
    let rpc = Arc::new(rpc);
    let scheduler = tokens_scheduler(&kit, rpc.clone());
    settle().await;

    let result = scheduler.run_now(TOKENS_JOB).await;
    settle().await;
    assert_eq!(result.unwrap_err(), RpcError::RateLimited.to_string());
    // Three answers and the refusal, and nobody after that was asked.
    assert_eq!(rpc.asked(), 4);
    let read = owners
        .iter()
        .filter(|owner| holds_tokens_of(&kit, **owner))
        .count();
    assert_eq!(read, 3);

    // It says so, and the node is not shown as down: it answered.
    let notices = kit.core.slices().notices.get();
    assert!(notices.items().iter().any(|notice| matches!(
        &notice.kind,
        NoticeKind::SyncFailed { job, .. } if job == TOKENS_JOB
    )));
    assert_ne!(kit.core.slices().network.get().reach, Reach::Unreachable);
    // And it waits before asking again.
    let waits = wait_of(&kit, TOKENS_JOB);
    assert_eq!(waits, INITIAL_BACKOFF.as_millis() as u64);
}

#[tokio::test]
async fn the_read_goes_on_from_where_a_node_stopped_it() {
    let kit = kit();
    let (owners, mut rpc) = book_of(&kit, 10);
    rpc.tokens_stop_after = Some((3, RpcError::RateLimited));
    let rpc = Arc::new(rpc);
    let scheduler = tokens_scheduler(&kit, rpc.clone());
    settle().await;

    scheduler.run_now(TOKENS_JOB).await.unwrap_err();
    settle().await;
    assert_eq!(
        owners
            .iter()
            .filter(|owner| holds_tokens_of(&kit, **owner))
            .count(),
        3
    );
    // Three answered, and the fourth is who it stopped at. That one goes first.
    scheduler.run_now(TOKENS_JOB).await.unwrap_err();
    let asked = rpc.tokens_asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 5);
    assert_eq!(asked[4], asked[3]);
}

#[tokio::test]
async fn a_node_that_refuses_every_address_is_a_failure_rather_than_a_quiet_nothing() {
    let kit = kit();
    let (_, mut rpc) = book_of(&kit, 3);
    rpc.tokens_fail = true;
    let scheduler = tokens_scheduler(&kit, Arc::new(rpc));
    settle().await;

    let err = scheduler.run_now(TOKENS_JOB).await.unwrap_err();
    assert_eq!(
        err,
        "The node would not read the token accounts of 3 address(es): token accounts are not served"
    );
}

#[tokio::test]
async fn refresh_says_how_far_it_got_when_a_node_stops_it() {
    let kit = kit();
    let (owners, mut rpc) = book_of(&kit, 5);
    rpc.tokens_stop_after = Some((3, RpcError::RateLimited));
    // The balances are one request, so two token accounts come back.
    let scheduler = balances_scheduler(&kit, Arc::new(rpc));
    settle().await;

    let err = scheduler.run_now(BALANCES_JOB).await.unwrap_err();
    settle().await;
    assert_eq!(
        err,
        format!(
            "Read the token accounts of 2 of 5 addresses. {}",
            RpcError::RateLimited
        )
    );
    let read = owners
        .iter()
        .filter(|owner| holds_tokens_of(&kit, **owner))
        .count();
    assert_eq!(read, 2);
}

#[tokio::test]
async fn what_moved_and_was_not_read_is_kept_for_the_next_run() {
    let kit = kit();
    let (owners, mut rpc) = book_of(&kit, 4);
    rpc.tokens_stop_after = Some((2, RpcError::RateLimited));
    let moved = Moved::default();
    moved.mark_all(&owners);
    let scheduler = Scheduler::new(kit.core.public());
    let rpc = Arc::new(rpc);
    register_balances(
        &scheduler,
        Arc::new(move || Ok(rpc.clone() as Arc<dyn SolanaRpc>)),
        moved.clone(),
    );
    scheduler.start();
    settle().await;

    scheduler.kick(BALANCES_JOB);
    settle().await;
    // One request for the balances and one owner read, then the node said stop.
    let mut left = moved.take();
    left.sort();
    let mut expected = owners[1..].to_vec();
    expected.sort();
    assert_eq!(left, expected);
}

#[tokio::test]
async fn a_few_addresses_refused_are_said_once_and_the_rest_are_read_with_no_waiting() {
    let kit = kit();
    let (owners, mut rpc) = book_of(&kit, 3);
    rpc.tokens_refused_for = vec![owners[1]];
    let scheduler = tokens_scheduler(&kit, Arc::new(rpc));
    settle().await;

    for _ in 0..2 {
        scheduler.run_now(TOKENS_JOB).await.unwrap();
        settle().await;
    }
    assert!(holds_tokens_of(&kit, owners[0]));
    assert!(!holds_tokens_of(&kit, owners[1]));
    assert!(holds_tokens_of(&kit, owners[2]));

    let notices = kit.core.slices().notices.get();
    let told: Vec<_> = notices
        .items()
        .iter()
        .filter(|notice| matches!(&notice.kind, NoticeKind::SyncFailed { job, .. } if job == TOKENS_JOB))
        .collect();
    assert_eq!(told.len(), 1);
    assert!(notice_row_text(told[0])
        .contains("The node would not read the token accounts of 1 address(es)"));

    // It is not a failure: the job waits its usual time, and does not back off.
    let status = kit.core.slices().sync.get();
    let job = status.job(TOKENS_JOB).unwrap();
    assert_eq!(job.last_error, None);
    assert!(job.last_success_ms.is_some());
    assert_eq!(
        wait_of(&kit, TOKENS_JOB),
        super::TOKENS_INTERVAL.as_millis() as u64
    );
}

#[tokio::test]
async fn refresh_says_which_addresses_it_could_not_read_and_reads_the_rest() {
    let kit = kit();
    let (owners, mut rpc) = book_of(&kit, 3);
    rpc.tokens_refused_for = vec![owners[1]];
    let scheduler = balances_scheduler(&kit, Arc::new(rpc));
    settle().await;

    let note = scheduler.run_now(BALANCES_JOB).await.unwrap().note.unwrap();
    assert_eq!(
        note,
        "Refreshed 3 owners, 2 token accounts. The node would not read the token accounts of 1 address(es): token accounts are not served"
    );
}

// ---- History.

fn history_scheduler(kit: &app_core::testing::Kit, rpc: Arc<FakeRpc>) -> Scheduler {
    history_scheduler_on(kit, Arc::new(Mutex::new(rpc)))
}

/// One whose node a test can swap for another between runs.
fn history_scheduler_on(kit: &app_core::testing::Kit, node: Arc<Mutex<Arc<FakeRpc>>>) -> Scheduler {
    let scheduler = Scheduler::new(kit.core.public());
    super::register_history(
        &scheduler,
        Arc::new(move || Ok(node.lock().unwrap().clone() as Arc<dyn SolanaRpc>)),
    );
    scheduler.start();
    scheduler
}

fn listed(byte: u8, slot: u64) -> wallet_core::AddressSignature {
    wallet_core::AddressSignature {
        signature: TxId::Signature(Signature::from([byte; 64])),
        slot,
        block_time: Some(1_700_000_000),
        err: None,
    }
}

#[tokio::test]
async fn history_reads_each_transaction_in_full_once() {
    let kit = kit();
    kit.core.create_vault("pw").unwrap();
    add_wallet(&kit, pk(1));
    let mut fake = FakeRpc::default();
    fake.history
        .insert(pk(1), vec![listed(2, 20), listed(1, 10)]);
    fake.landed.insert(
        TxId::Signature(Signature::from([2; 64])),
        wallet_core::LandedTx {
            slot: 20,
            block_time: Some(1_700_000_000),
            wire: vec![1, 2, 3],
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
    let rpc = Arc::new(fake);
    let scheduler = history_scheduler(&kit, rpc.clone());
    settle().await;

    scheduler.run_now(super::HISTORY_JOB).await.unwrap();
    let history = kit.core.slices().history.get();
    let shown: Vec<_> = history
        .on(&Cluster::Devnet)
        .map(|entry| entry.signature)
        .collect();
    assert_eq!(
        shown,
        vec![
            TxId::Signature(Signature::from([2; 64])),
            TxId::Signature(Signature::from([1; 64]))
        ]
    );
    let entry = history
        .get(&TxId::Signature(Signature::from([2; 64])))
        .unwrap();
    assert_eq!(history.landed(entry).unwrap().fee, 5_000);

    // Again: the one kept is not asked for; the one the node lacked is.
    rpc.landed_asked.lock().unwrap().clear();
    scheduler.run_now(super::HISTORY_JOB).await.unwrap();
    assert_eq!(
        *rpc.landed_asked.lock().unwrap(),
        vec![TxId::Signature(Signature::from([1; 64]))]
    );
}

#[tokio::test]
async fn a_listing_settles_the_notice_of_one_nobody_could_find() {
    let kit = kit();
    kit.core.create_vault("pw").unwrap();
    add_wallet(&kit, pk(1));
    let mut fake = FakeRpc::default();
    let failed = wallet_core::AddressSignature {
        err: Some("boom".into()),
        ..listed(3, 30)
    };
    fake.history
        .insert(pk(1), vec![failed, listed(2, 20), listed(1, 10)]);
    let sig = |byte: u8| TxId::Signature(Signature::from([byte; 64]));
    let notice = |byte: u8, cluster: Cluster, status: TxStatus| {
        kit.core.notices_push(NoticeKind::Transaction {
            flow: 1,
            signature: sig(byte),
            cluster,
            label: "Sign".into(),
            status,
        })
    };
    notice(1, Cluster::Devnet, TxStatus::Expired);
    notice(2, Cluster::Testnet, TxStatus::Unknown);
    notice(3, Cluster::Devnet, TxStatus::Unknown);
    notice(4, Cluster::Devnet, TxStatus::Expired);
    let scheduler = history_scheduler(&kit, Arc::new(fake));
    settle().await;
    scheduler.run_now(super::HISTORY_JOB).await.unwrap();

    let notices = kit.core.slices().notices.get();
    let status = |byte: u8| {
        notices
            .items()
            .iter()
            .find_map(|notice| match &notice.kind {
                NoticeKind::Transaction {
                    signature, status, ..
                } if *signature == sig(byte) => Some(status.clone()),
                _ => None,
            })
    };
    assert_eq!(status(1), Some(TxStatus::Confirmed { slot: 10 }));
    assert_eq!(status(2), Some(TxStatus::Unknown), "of another network");
    assert_eq!(
        status(3),
        Some(TxStatus::Failed {
            error: "boom".into()
        })
    );
    assert_eq!(status(4), Some(TxStatus::Expired), "not listed");
}

#[tokio::test]
async fn older_transactions_load_a_page_at_a_time_until_the_first() {
    let kit = kit();
    kit.core.create_vault("pw").unwrap();
    add_wallet(&kit, pk(1));
    // Sixty transactions, newest first: the newest page, then two older.
    let mut fake = FakeRpc::default();
    let all: Vec<_> = (1..=60u8).rev().map(|n| listed(n, u64::from(n))).collect();
    fake.history.insert(pk(1), all);
    let rpc = Arc::new(fake);
    let scheduler = history_scheduler(&kit, rpc.clone());
    settle().await;
    scheduler.run_now(super::HISTORY_JOB).await.unwrap();
    let kept = || kit.core.slices().history.get().on(&Cluster::Devnet).count();
    assert_eq!(kept(), wallet_flows::history::HISTORY_PAGE);

    let core = kit.core.public();
    let node: Arc<dyn SolanaRpc> = rpc.clone();
    assert_eq!(
        super::load_older(&core, node.clone(), &[pk(1)]).await,
        Ok(25)
    );
    assert_eq!(kept(), 50);
    assert!(!kit
        .core
        .slices()
        .history
        .get()
        .reached_start(&Cluster::Devnet, &pk(1)));
    assert_eq!(
        super::load_older(&core, node.clone(), &[pk(1)]).await,
        Ok(10)
    );
    assert_eq!(kept(), 60);
    assert!(kit
        .core
        .slices()
        .history
        .get()
        .reached_start(&Cluster::Devnet, &pk(1)));
    // Nothing is older, so the node is not asked again.
    let asked = rpc.asked();
    assert_eq!(super::load_older(&core, node, &[pk(1)]).await, Ok(0));
    assert_eq!(rpc.asked(), asked);
}

/// A node that lists the transactions `slots` of wallet 1, one a slot.
fn node_with(slots: std::ops::RangeInclusive<u8>) -> FakeRpc {
    let mut fake = FakeRpc::default();
    fake.history.insert(
        pk(1),
        slots.rev().map(|n| listed(n, u64::from(n))).collect(),
    );
    fake
}

/// A wallet whose first ten transactions are kept, on a node that a test swaps.
async fn ten_kept() -> (app_core::testing::Kit, Scheduler, Arc<Mutex<Arc<FakeRpc>>>) {
    let kit = kit();
    kit.core.create_vault("pw").unwrap();
    add_wallet(&kit, pk(1));
    let node = Arc::new(Mutex::new(Arc::new(node_with(1..=10))));
    let scheduler = history_scheduler_on(&kit, node.clone());
    settle().await;
    scheduler.run_now(super::HISTORY_JOB).await.unwrap();
    assert_eq!(kept(&kit), 10);
    assert!(says_all_kept(&kit));
    (kit, scheduler, node)
}

fn kept(kit: &app_core::testing::Kit) -> usize {
    kit.core.slices().history.get().on(&Cluster::Devnet).count()
}

/// Whether the pane would say there is nothing more than it shows.
fn says_all_kept(kit: &app_core::testing::Kit) -> bool {
    let history = kit.core.slices().history.get();
    history.reached_start(&Cluster::Devnet, &pk(1))
        && history.gaps(&Cluster::Devnet, &[pk(1)]).is_empty()
}

/// The slots after which the pane says some may be missing.
fn gaps(kit: &app_core::testing::Kit) -> Vec<u64> {
    let history = kit.core.slices().history.get();
    let after = history.gaps(&Cluster::Devnet, &[pk(1)]);
    after
        .iter()
        .map(|signature| history.get(signature).unwrap().slot.unwrap())
        .collect()
}

#[tokio::test]
async fn more_new_transactions_than_a_page_are_all_listed() {
    let (kit, scheduler, node) = ten_kept().await;
    *node.lock().unwrap() = Arc::new(node_with(1..=70));
    scheduler.run_now(super::HISTORY_JOB).await.unwrap();
    assert_eq!(kept(&kit), 70);
    assert!(says_all_kept(&kit));
}

#[tokio::test]
async fn a_failure_half_way_leaves_a_gap_that_is_said_and_filled_later() {
    let (kit, scheduler, node) = ten_kept().await;
    *node.lock().unwrap() = Arc::new(FakeRpc {
        history_stop_after: Some((1, RpcError::Timeout)),
        ..node_with(1..=70)
    });
    let _ = scheduler.run_now(super::HISTORY_JOB).await;
    assert_eq!(kept(&kit), 35);
    assert!(!says_all_kept(&kit));
    assert_eq!(gaps(&kit), [46]);

    *node.lock().unwrap() = Arc::new(node_with(1..=70));
    scheduler.run_now(super::HISTORY_JOB).await.unwrap();
    assert_eq!(kept(&kit), 70);
    assert!(says_all_kept(&kit));
}

#[tokio::test]
async fn what_a_node_forgot_stays_a_gap() {
    let (kit, scheduler, node) = ten_kept().await;
    // It keeps the newest 30 of 70, and this device the first 10.
    let forgetful = Arc::new(node_with(41..=70));
    *node.lock().unwrap() = forgetful.clone();
    scheduler.run_now(super::HISTORY_JOB).await.unwrap();
    assert_eq!(kept(&kit), 40);
    assert!(!says_all_kept(&kit));
    assert_eq!(gaps(&kit), [41]);

    // The node has no more of it, so a run on its own does not ask again.
    let asked = || forgetful.history_asked.load(Ordering::Relaxed);
    let before = asked();
    scheduler.kick(super::HISTORY_JOB);
    settle().await;
    assert_eq!(asked(), before + 1);

    // One that kept them all fills it when the user refreshes.
    *node.lock().unwrap() = Arc::new(node_with(1..=70));
    scheduler.run_now(super::HISTORY_JOB).await.unwrap();
    assert_eq!(kept(&kit), 70);
    assert!(says_all_kept(&kit));
}

#[tokio::test]
async fn an_older_page_a_node_forgot_is_not_asked_for_again() {
    let (kit, _, _) = ten_kept().await;
    let core = kit.core.public();
    // A listing as an old version left it, whose oldest this node forgot.
    let full: Vec<_> = (100..125u8)
        .rev()
        .map(|n| listed(n, u64::from(n)))
        .collect();
    core.history_deferred("test", |history| {
        history.merge_page(&Cluster::Devnet, pk(2), None, &full, 25, 1)
    });
    let node: Arc<FakeRpc> = Arc::new(FakeRpc::default());
    let rpc: Arc<dyn SolanaRpc> = node.clone();
    assert_eq!(super::load_older(&core, rpc.clone(), &[pk(2)]).await, Ok(0));
    assert_eq!(node.asked(), 1);
    assert_eq!(super::load_older(&core, rpc, &[pk(2)]).await, Ok(0));
    assert_eq!(node.asked(), 1);
}

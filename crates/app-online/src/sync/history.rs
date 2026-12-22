//! Transaction history: the latest transactions of each wallet, listed, and
//! each read in full once. What is kept is not asked for again, so a run only
//! reads what is new, and fills gaps earlier runs left. Public data: runs
//! while the vault is locked.

use std::sync::Arc;
use std::time::Duration;

use app_core::history::Place;
use app_core::{NoticeKind, Outcome, PublicCore, TxStatus};
use solana_pubkey::Pubkey;
use solana_signature::Signature;
use wallet_core::{Cluster, SolanaRpc};
use wallet_flows::history::{
    list, list_older, read, Listed, DETAILS_PER_READ, GAP_PAGE, HISTORY_PAGE,
};

use super::balances::{note_answered, note_reach, wallet_addresses, RpcFn};
use super::scheduler::{
    Cancelled, JobCtx, JobFn, JobOk, JobResult, Scheduler, Trigger, HISTORY_JOB,
};

/// How often the wallets' transactions are listed while nothing says one
/// happened. The activity feed and a transaction landing list them at once.
pub const HISTORY_INTERVAL: Duration = Duration::from_secs(120);

/// Register the history job on `scheduler`. `rpc` is usually
/// [`Monitor::rpc`](crate::Monitor::rpc).
pub fn register_history(scheduler: &Scheduler, rpc: RpcFn) {
    let work: JobFn = Arc::new(move |ctx| {
        let rpc = rpc.clone();
        Box::pin(async move { run_history(ctx, rpc).await })
    });
    scheduler.register(HISTORY_JOB, HISTORY_INTERVAL, work);
}

/// List the latest transactions of every wallet, then a page of the newest
/// gap of each that has one, then read in full those not read yet, newest
/// first, up to [`DETAILS_PER_READ`]. A gap the node had no more of is asked
/// for again only when the user refreshes.
pub async fn run_history(ctx: JobCtx, rpc: RpcFn) -> JobResult {
    let addresses = wallet_addresses(&ctx.core.slices().wallets.get());
    if addresses.is_empty() {
        return Ok(JobOk::default());
    }
    let rpc = rpc().map_err(|err| err.to_string())?;
    let cluster = ctx.core.slices().network.get().cluster.clone();
    if ctx.trigger == Trigger::User {
        ctx.core
            .history_deferred("history_retry_gaps", |history| history.retry_gaps(&cluster));
    }

    let listed = ctx
        .run_cancellable(list(rpc.as_ref(), &addresses, HISTORY_PAGE))
        .await
        .map_err(|Cancelled| "sync job was cancelled.".to_string())?;
    if ctx.is_cancelled() {
        return Err("sync job was cancelled.".into());
    }
    if !listed.addresses.is_empty() {
        note_answered(&ctx.core);
    }
    merge(&ctx.core, &cluster, &listed, &[], HISTORY_PAGE);

    let gaps = if listed.stopped.is_some() {
        // A node that stopped answering is not asked for more.
        Vec::new()
    } else {
        let history = ctx.core.slices().history.get();
        let from = |address: &Pubkey| Some((*address, history.fill_from(&cluster, address)?));
        addresses.iter().filter_map(from).collect()
    };
    let filled = ctx
        .run_cancellable(list_older(rpc.as_ref(), &signatures(&gaps), GAP_PAGE))
        .await
        .map_err(|Cancelled| "sync job was cancelled.".to_string())?;
    if ctx.is_cancelled() {
        return Err("sync job was cancelled.".into());
    }
    merge(&ctx.core, &cluster, &filled, &gaps, GAP_PAGE);
    settle_notices(&ctx.core, &cluster);

    let wanted = ctx
        .core
        .slices()
        .history
        .get()
        .wanting_details(&cluster, DETAILS_PER_READ);
    let done = ctx
        .run_cancellable(read(rpc.as_ref(), &wanted))
        .await
        .map_err(|Cancelled| "sync job was cancelled.".to_string())?;
    if ctx.is_cancelled() {
        return Err("sync job was cancelled.".into());
    }
    let read_count = done.landed.len();
    ctx.core.history_deferred("history_landed", |history| {
        let mut changed = false;
        for (signature, landed) in done.landed {
            changed |= history.set_landed(&signature, &cluster, landed);
        }
        changed
    });

    // What was read stands, and the rest waits for the next run.
    if let Some(err) = &listed.stopped {
        note_reach(&ctx.core, err);
        if listed.addresses.is_empty() {
            return Err(err.to_string());
        }
        return Err(format!(
            "Listed the transactions of {} of {} wallets. {err}",
            listed.addresses.len(),
            addresses.len(),
        ));
    }
    if let Some(err) = &filled.stopped {
        note_reach(&ctx.core, err);
        return Err(err.to_string());
    }
    if let Some(err) = &done.stopped {
        note_reach(&ctx.core, err);
        return Err(format!(
            "Read {read_count} of {} transactions in full. {err}",
            wanted.len(),
        ));
    }
    Ok(JobOk {
        note: Some(format!(
            "Listed the transactions of {} wallets, and read {read_count} in full.",
            addresses.len()
        )),
        ..JobOk::default()
    })
}

fn signatures(from: &[(Pubkey, Place)]) -> Vec<(Pubkey, Signature)> {
    from.iter()
        .map(|(address, place)| (*address, place.signature))
        .collect()
}

/// Keep what `found` lists: each address's newest, or those before its place
/// in `from`, asked for `limit` at a time.
fn merge(
    core: &PublicCore,
    cluster: &Cluster,
    found: &Listed,
    from: &[(Pubkey, Place)],
    limit: usize,
) {
    let now = (core.ports().clock.now_ms() / 1000) as i64;
    core.history_deferred("history_listed", |history| {
        let mut changed = false;
        for (address, items) in &found.addresses {
            let before = from.iter().find(|(of, _)| of == address);
            let before = before.map(|(_, place)| *place);
            changed |= history.merge_page(cluster, *address, before, items, limit, now);
        }
        changed
    });
}

/// Correct the notices that say a transaction of `cluster` did not land, or
/// that nobody knows, for those the history has: they landed.
fn settle_notices(core: &PublicCore, cluster: &Cluster) {
    let history = core.slices().history.get();
    for notice in core.slices().notices.get().items() {
        let NoticeKind::Transaction {
            signature,
            cluster: sent_on,
            status:
                TxStatus::Expired | TxStatus::Unknown | TxStatus::NotSent | TxStatus::Rejected { .. },
            ..
        } = &notice.kind
        else {
            continue;
        };
        if sent_on != cluster {
            continue;
        }
        let Some(entry) = history
            .on(cluster)
            .find(|entry| entry.signature == *signature)
        else {
            continue;
        };
        let status = match (&entry.outcome, entry.slot) {
            (Outcome::Succeeded, Some(slot)) => TxStatus::Confirmed { slot },
            (Outcome::Failed { error }, _) => TxStatus::Failed {
                error: error.clone(),
            },
            _ => continue,
        };
        core.notices_set_tx_status(*signature, status);
    }
}

/// The page of each of `addresses` before the oldest kept, each read in full
/// at once so its row says what it did. An address whose first transaction
/// is kept, or that has not been listed yet, is left out. Answers how many
/// transactions were listed. What was read stands when a node stops it.
pub async fn load_older(
    core: &PublicCore,
    rpc: Arc<dyn SolanaRpc>,
    addresses: &[Pubkey],
) -> Result<usize, String> {
    let cluster = core.slices().network.get().cluster.clone();
    let from = {
        let history = core.slices().history.get();
        let from = |address: &Pubkey| Some((*address, history.older_from(&cluster, address)?));
        addresses.iter().filter_map(from).collect::<Vec<_>>()
    };
    if from.is_empty() {
        return Ok(0);
    }
    let listed = list_older(rpc.as_ref(), &signatures(&from), HISTORY_PAGE).await;
    let found: Vec<Signature> = listed
        .addresses
        .iter()
        .flat_map(|(_, items)| items.iter().map(|item| item.signature))
        .collect();
    merge(core, &cluster, &listed, &from, HISTORY_PAGE);

    let wanted: Vec<Signature> = {
        let history = core.slices().history.get();
        found
            .iter()
            .filter(|signature| {
                history
                    .get(signature)
                    .is_some_and(|entry| entry.wants_details())
            })
            .copied()
            .collect()
    };
    let done = read(rpc.as_ref(), &wanted).await;
    core.history_deferred("history_landed", |history| {
        let mut changed = false;
        for (signature, landed) in done.landed {
            changed |= history.set_landed(&signature, &cluster, landed);
        }
        changed
    });
    match listed.stopped.or(done.stopped) {
        Some(err) => Err(err.to_string()),
        None => Ok(found.len()),
    }
}

/// List the transactions again as soon as a wallet is added, so its history
/// does not wait for the next run.
pub fn watch_wallets(core: PublicCore, scheduler: Scheduler) {
    let mut wallets = core.slices().wallets.subscribe();
    core.ports().spawner.spawn(Box::pin(async move {
        let mut last = wallet_addresses(&wallets.borrow_and_update());
        while wallets.changed().await.is_ok() {
            let now = wallet_addresses(&wallets.borrow_and_update());
            if now.iter().any(|address| !last.contains(address)) {
                scheduler.kick(HISTORY_JOB);
            }
            last = now;
        }
    }));
}

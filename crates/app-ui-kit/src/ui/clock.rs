//! Keeping a blockhash countdown up to date while the app is online.

use crate::actions::unix_now;
use crate::state::forms::{BlockhashClock, BlockhashExpiry};
use crate::state::use_network;
use app_core::Reach;
use dioxus::prelude::*;
use wallet_core::{TxLifetime, FRESH_BLOCKHASH_BLOCKS};

/// Owns the 1 Hz clock. Writes `expired` only when the boolean flips, so
/// parents do not re-render every second. Updates `label` every tick for a
/// leaf that displays it.
#[component]
pub fn BlockhashCountdown(
    clock: BlockhashClock,
    lifetime: Option<TxLifetime>,
    mut expired: Signal<bool>,
    mut label: Signal<String>,
) -> Element {
    // Subscribing here re-renders this leaf every second; parents only see
    // `expired` / `label` when those values change.
    let tick = use_blockhash_clock(clock, lifetime);
    let _ = tick;
    let value = clock.expired(unix_now());
    if *expired.peek() != value {
        expired.set(value);
    }
    let text = countdown_text(clock).unwrap_or_else(|| "…".into());
    if *label.peek() != text {
        label.set(text);
    }
    rsx! {}
}

/// The ticking label written by [`BlockhashCountdown`]. A leaf so only this
/// redraws each second.
#[component]
pub fn CountdownLabel(label: Signal<String>) -> Element {
    rsx! { "{label()}" }
}

/// Poll the node about the blockhash of `lifetime` while the app is online:
/// the height about every 10 seconds, whether the hash is still valid about
/// every 5. Returns a counter that moves every second, so the countdown
/// redraws. There is no clock for a durable nonce, or when nothing is loaded.
///
/// The node is not asked while it is unreachable, and not at all once it has
/// said the hash is no longer valid or the height has passed its expiry: the
/// countdown then stays at "expired".
///
/// A clock that was reset is read again at once, and what the node had yet to
/// say is dropped: another transaction is on it, or another network in use.
///
/// A clock without an expiry gets an estimate: the blockhash was fresh when
/// the height was first read.
pub fn use_blockhash_clock(clock: BlockhashClock, lifetime: Option<TxLifetime>) -> u64 {
    let network = use_network();
    let mut tick = use_signal(|| 0u64);
    // Bumped whenever polling starts or stops, so an older loop ends.
    let mut generation = use_signal(|| 0u64);
    let online = network.is_some();
    let round = (clock.round)();
    use_effect(use_reactive!(|(lifetime, online, round)| {
        let mine = *generation.peek() + 1;
        generation.set(mine);
        let Some(TxLifetime::Blockhash(hash)) = lifetime.filter(|_| online) else {
            return;
        };
        let Some(network) = network else {
            return;
        };
        let current = move || *generation.peek() == mine && *clock.round.peek() == round;
        let BlockhashClock {
            mut expiry,
            mut height,
            mut valid,
            ..
        } = clock;
        // An answer about an earlier hash says nothing about this one.
        valid.set(None);
        spawn(async move {
            let mut elapsed = 0u64;
            loop {
                crate::rt::sleep(std::time::Duration::from_secs(1)).await;
                if !current() {
                    break;
                }
                elapsed += 1;
                tick.set(elapsed);
                if network.status().reach == Reach::Unreachable {
                    continue;
                }
                let Ok(rpc) = network.rpc() else {
                    continue;
                };
                if elapsed == 1 || elapsed.is_multiple_of(5) {
                    if let Ok(answer) = rpc.is_blockhash_valid(&hash).await {
                        if !current() {
                            break;
                        }
                        valid.set(Some(answer));
                        if !answer {
                            break;
                        }
                    }
                }
                if elapsed == 1 || elapsed.is_multiple_of(10) {
                    if let Ok(read) = rpc.get_block_height().await {
                        if !current() {
                            break;
                        }
                        if expiry.peek().is_none() {
                            expiry.set(Some(BlockhashExpiry {
                                last_valid_height: read.saturating_add(FRESH_BLOCKHASH_BLOCKS),
                                exact: false,
                            }));
                        }
                        height.set(Some((read, unix_now())));
                        let past = expiry
                            .peek()
                            .is_some_and(|expiry| read > expiry.last_valid_height);
                        if past {
                            break;
                        }
                    }
                }
            }
        });
    }));
    tick()
}

/// "0:42", "about 0:42" for an estimate, or "expired". None before the node
/// has been asked.
pub fn countdown_text(clock: BlockhashClock) -> Option<String> {
    let (reading, exact) = clock.reading(unix_now())?;
    let time = wallet_core::format_countdown(reading.seconds_left);
    Some(if reading.expired {
        "expired".into()
    } else if exact {
        time
    } else {
        format!("about {time}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::forms::use_blockhash_clock_state;
    use crate::state::session::OnlineHooks;
    use crate::state::submit::SubmitHandle;
    use crate::state::use_session;
    use crate::Network;
    use app_core::testing::kit;
    use app_core::Core;
    use dioxus::dioxus_core::{NoOpMutations, ScopeId, VirtualDom};
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use wallet_core::SolanaRpc;
    use wallet_flows::testing::FakeRpc;

    #[derive(Clone)]
    struct Held {
        core: Core,
        rpc: Arc<FakeRpc>,
        clock: Rc<Cell<Option<BlockhashClock>>>,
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
        use_context_provider(|| Some(Network::new(session)));
        let clock = use_blockhash_clock_state();
        held.clock.set(Some(clock));
        let hash = solana_hash::Hash::new_from_array([3; 32]);
        use_blockhash_clock(clock, Some(TxLifetime::Blockhash(hash)));
        rsx! {}
    }

    async fn run_for(dom: &mut VirtualDom, time: Duration) {
        let until = Instant::now() + time;
        while Instant::now() < until {
            let _ = tokio::time::timeout(Duration::from_millis(40), dom.wait_for_work()).await;
            dom.render_immediate(&mut NoOpMutations);
        }
    }

    /// Forgotten, as when the app moves to another network, the height is read
    /// again at once, not at the next turn of a loop that asked the old one.
    #[tokio::test]
    async fn a_clock_forgotten_is_read_again_at_once() {
        let kit = kit();
        kit.core.create_vault("pw").unwrap();
        let clock = Rc::new(Cell::new(None));
        let mut dom = VirtualDom::new_with_props(
            app,
            Held {
                core: kit.core.clone(),
                rpc: Arc::new(FakeRpc::default()),
                clock: clock.clone(),
            },
        );
        dom.rebuild_in_place();
        let clock = clock.get().unwrap();
        run_for(&mut dom, Duration::from_millis(1500)).await;
        dom.in_scope(ScopeId::ROOT, || {
            assert!(clock.height.peek().is_some());
            clock.reset(None);
            assert!(clock.height.peek().is_none());
        });
        run_for(&mut dom, Duration::from_millis(1500)).await;
        dom.in_scope(ScopeId::ROOT, || {
            assert!(clock.height.peek().is_some());
            assert!(clock.expiry.peek().is_some());
        });
    }
}

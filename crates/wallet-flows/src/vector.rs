//! Vector wallets: what signing for one needs from the chain, the
//! transaction that creates its account, the one that moves it to a key
//! another device signed for, and the one that closes an emptied wallet's
//! account for its rent.

use crate::error::{FlowError, Prepared};
use crate::migrate;
use solana_pubkey::Pubkey;
use wallet_core::migrate::NonceHeld;
use wallet_core::protocol::{AccountState, KeyRotation, MoveProof};
use wallet_core::relay::{
    vector_accounts, wrap_close_for_signers, xmss_keep, CannotSign, VectorContext, VectorWrap,
};
use wallet_core::stake::StakeAccount;
use wallet_core::token_plan::Held;
use wallet_core::vector::{
    account_state, commitment, initialize_at, local_leaf_floor, move_proof, moved, moved_to,
    must_rotate, rotation as build_rotation, rotation_message, system_pda, unfinished_at, verify,
    xmss_signature_leaf, xmss_update, LeafMarks, SchemeId, VectorAccount, VectorError,
    VectorSigner, WalletAccount, WalletKeys, XmssArrival, XmssChain, XmssSeen, HEADER_LEN,
    HEAD_LEN, PROGRAM_ID,
};
use wallet_core::{
    compile_for_signers, format_sol, ComputeBudgetSpec, DecodedTx, LandedTx, RouteStep, RpcError,
    SigningRoute, SolanaRpc, TxId, TypedSigners, VaultStore, WalletId, WalletRecord,
};

/// What is known of each Vector account the `Advance` of `tx` lists: what
/// the chain says now, over what `known` says.
///
/// The nonce and the key that verifies come from the account. A key the
/// account does not keep (Falcon-512's) comes from `known`, when the account
/// holds it. An account the chain takes no signature for says why
/// ([`VectorContext::cannot_sign`]): one the program has not finished
/// creating, or finished moving to the key `known` names; one `Migrate`
/// moved, finished or not, to a key its address was not made for (its seed
/// is not that of the key it holds, under its verifier now) and that is not
/// the key `known` names, which a wallet this app moved signs with; or one
/// of a verifier this build does not know. Only a
/// finished account of a verifier this build reads has a nonce. Its scheme
/// is its verifier's, or else what `known` says, or else its `Verify`'s.
/// An account the node does not have, or that the program does not own, is
/// as `known` says, or left out. Only each account's head is read
/// ([`HEAD_LEN`]): its header and key say all this, and what a verifier
/// adds to a key is not needed here.
///
/// An XMSS account rotates to keys its seed does not name, so one moved to
/// another XMSS key is not told apart here; its key refuses to sign
/// (`NotCurrentKey`).
pub async fn read_context(
    rpc: &dyn SolanaRpc,
    tx: &DecodedTx,
    known: &[VectorContext],
) -> Result<Vec<VectorContext>, RpcError> {
    let listed = vector_accounts(tx);
    let verifies: Vec<(Pubkey, Option<SchemeId>)> =
        wallet_core::vector::read_advance(&tx.native_instructions())
            .map(|read| {
                read.signers
                    .iter()
                    .map(|signer| (signer.account, signer.scheme))
                    .collect()
            })
            .unwrap_or_default();
    let read = rpc.get_account_heads(&listed, HEAD_LEN).await?;
    Ok(listed
        .iter()
        .zip(read)
        .filter_map(|(address, raw)| {
            let before = known.iter().find(|context| context.account == *address);
            let Some((raw, len)) = raw.filter(|(raw, _)| raw.owner == PROGRAM_ID) else {
                return before.cloned();
            };
            let earlier = before.map(|context| context.scheme).or_else(|| {
                verifies
                    .iter()
                    .find(|(account, _)| account == address)
                    .and_then(|(_, scheme)| *scheme)
            });
            let refused = |scheme: Option<SchemeId>, why: CannotSign| {
                Some(VectorContext {
                    account: *address,
                    scheme: scheme.or(earlier)?,
                    nonce: None,
                    key: before.and_then(|context| context.key.clone()),
                    leaf_floor: 0,
                    cannot_sign: Some(why),
                })
            };
            // The key `known` says verifies for the account: a wallet this
            // app moved there with `Migrate` signs with a key its address was
            // not made for, and the account holding it is no move away.
            let known_key =
                before.and_then(|context| Some((context.scheme, context.key.as_deref()?)));
            if let Some((scheme, own)) = unfinished_at(&PROGRAM_ID, &raw) {
                let moved_here = known_key.is_some_and(|(known, key)| {
                    Some(known) == scheme && moved_to(&PROGRAM_ID, &raw, &[(known, key)]).is_some()
                });
                let why = if own || moved_here {
                    CannotSign::Unfinished
                } else {
                    CannotSign::Moved { now: scheme }
                };
                return refused(scheme, why);
            }
            let account = match VectorAccount::parse_head(&PROGRAM_ID, &raw, len) {
                Ok(account) => account,
                Err(VectorError::UnknownVerifier(_)) => {
                    return refused(None, CannotSign::Moved { now: None })
                }
                // Not an account the program would have written: as `known`
                // says, with no nonce to sign over.
                Err(_) => {
                    return before.map(|context| VectorContext {
                        nonce: None,
                        ..context.clone()
                    })
                }
            };
            let key = match account.current_key() {
                Some(key) => Some(key.to_vec()),
                None => before
                    .and_then(|context| context.key.as_deref())
                    .filter(|key| account.holds(key))
                    .map(<[u8]>::to_vec),
            };
            Some(VectorContext {
                account: *address,
                scheme: account.scheme,
                nonce: Some(account.nonce),
                key,
                leaf_floor: account.next_leaf().unwrap_or(0),
                cannot_sign: (account.moved_from_its_address()
                    && !known_key
                        .is_some_and(|(known, key)| known == account.scheme && account.holds(key)))
                .then_some(CannotSign::Moved {
                    now: Some(account.scheme),
                }),
            })
        })
        .collect())
}

/// The first Vector account `tx` acts as that the chain, as `now`
/// ([`read_context`]) has it, takes no signature for, and why: one moved by
/// `Migrate` to a key its address was not made for, or to a verifier this
/// build does not know ([`VectorError::Migrated`]); one still being created
/// ([`VectorError::Unfinished`]); one whose scheme now is not its
/// `Verify`'s; or, for a scheme whose key never changes, one holding
/// another key than `before` (what the transaction was built with) has. The
/// first three need no key from `before`: a device that signs with no node
/// cannot tell them, and the device that sends refuses here what would not
/// land. An XMSS account moved to another XMSS key is not told apart.
pub fn moved_signer(
    tx: &DecodedTx,
    before: &[VectorContext],
    now: &[VectorContext],
) -> Option<VectorError> {
    let instructions = tx.native_instructions();
    let read = wallet_core::vector::read_advance(&instructions).ok()?;
    read.signers.iter().find_map(|signer| {
        let scheme = signer.scheme?;
        let now = now
            .iter()
            .find(|context| context.account == signer.account)?;
        if let Some(why) = now.cannot_sign {
            return Some(why.error(scheme));
        }
        if now.scheme != scheme {
            return Some(moved(scheme, Some(now.scheme)));
        }
        let built = before
            .iter()
            .find(|context| context.account == signer.account)
            .and_then(|context| context.key.as_deref());
        let other = matches!((built, now.key.as_deref()), (Some(built), Some(now)) if built != now);
        (!scheme.is_stateful() && other).then(|| moved(scheme, Some(scheme)))
    })
}

/// [`moved_signer`] of `tx` as the node has its accounts now, before it is
/// sent. A node that cannot answer refuses nothing: sending it asks again.
pub async fn refuse_moved_signers(
    rpc: &dyn SolanaRpc,
    tx: &DecodedTx,
    before: &[VectorContext],
) -> Result<(), String> {
    if vector_accounts(tx).is_empty() {
        return Ok(());
    }
    let Ok(now) = read_context(rpc, tx, before).await else {
        return Ok(());
    };
    moved_signer(tx, before, &now).map_or(Ok(()), |moved| Err(moved.to_string()))
}

/// The Vector account at `address`, when it is a complete account of our
/// program. `None` when the node has no account there, or one that is not
/// ours or not yet fully expanded.
pub async fn read_account(
    rpc: &dyn SolanaRpc,
    address: &Pubkey,
) -> Result<Option<VectorAccount>, RpcError> {
    let Some(raw) = rpc.get_account(address).await? else {
        return Ok(None);
    };
    Ok(VectorAccount::parse(&PROGRAM_ID, &raw).ok())
}

/// What is at the address of each Vector wallet of `wallets`, in the order
/// asked: [`WalletKeys::read_head`] of what the node has at its account, in
/// one request per hundred. Only each account's head
/// is read ([`HEAD_LEN`]), so a page of MAYO-2 wallets, 122 KB an account,
/// does not read megabytes.
pub async fn read_wallet_accounts(
    rpc: &dyn SolanaRpc,
    wallets: &[WalletKeys],
) -> Result<Vec<WalletAccount>, RpcError> {
    let addresses: Vec<Pubkey> = wallets.iter().map(|keys| keys.account).collect();
    Ok(rpc
        .get_account_heads(&addresses, HEAD_LEN)
        .await?
        .into_iter()
        .zip(wallets)
        .map(|(raw, keys)| keys.read_head(raw.as_ref().map(|(raw, len)| (raw, *len))))
        .collect())
}

/// Which of `candidates`, each a scheme and key this device holds, the
/// Vector account `account` was moved to by the program's `Migrate`,
/// finished or not ([`moved_to`]). `None` when the node has nothing there,
/// or an account of none of them.
pub async fn moved_to_which(
    rpc: &dyn SolanaRpc,
    account: &Pubkey,
    candidates: &[(SchemeId, Vec<u8>)],
) -> Result<Option<usize>, RpcError> {
    let read = rpc
        .get_account_heads(std::slice::from_ref(account), HEAD_LEN)
        .await?
        .into_iter()
        .next()
        .flatten();
    let candidates: Vec<(SchemeId, &[u8])> = candidates
        .iter()
        .map(|(scheme, key)| (*scheme, key.as_slice()))
        .collect();
    Ok(read.and_then(|(raw, _)| moved_to(&PROGRAM_ID, &raw, &candidates)))
}

/// What the chain says of the account of the Vector wallet of `keys`, as the
/// device that holds the key
/// takes it: the state an online device shows that device as a QR
/// ([`account_state`]), read here for this device's own Rotate key. The
/// head is read, as the Wallets list reads it, and judged the same way
/// ([`read_wallet_accounts`]).
///
/// Refused, saying what to do, when there is no account its key signs for:
/// none on this cluster yet, one part way created (Initialize needs only the
/// fee payer, so it comes first, then Rotate key), one `Migrate` moved to a
/// key the wallet does not hold, or something else at its address.
pub async fn read_account_state(
    rpc: &dyn SolanaRpc,
    keys: &WalletKeys,
) -> Result<AccountState, FlowError> {
    let (account, scheme, key) = (keys.account, keys.scheme, keys.key.as_slice());
    let read = read_wallet_accounts(rpc, std::slice::from_ref(keys))
        .await?
        .into_iter()
        .next();
    match read {
        Some(WalletAccount::Ready(read)) => Ok(account_state(&account, &read, key)),
        None | Some(WalletAccount::Absent) => Err(FlowError::refused(
            "Its account is not initialized on this cluster yet, so it has no key to move from. Press Initialize in this wallet's Settings, then Rotate key.",
        )),
        Some(WalletAccount::Unfinished { .. }) => Err(FlowError::refused(
            "Its account is part way created on this cluster. Press Initialize in this wallet's Settings to finish it, then Rotate key.",
        )),
        Some(WalletAccount::Committed) => Err(FlowError::refused(
            "Its account is part way moved to this wallet's key on this cluster. Press Initialize in this wallet's Settings to finish the move, then Rotate key.",
        )),
        Some(WalletAccount::Rotating { .. }) => Err(FlowError::refused(ROTATING)),
        Some(WalletAccount::Moved { now }) => Err(FlowError::refused(moved(scheme, now))),
        Some(WalletAccount::Unusable(why)) => Err(FlowError::refused(format!(
            "What is at this wallet's address is not an account it can use, and Initialize cannot make it one: {why}"
        ))),
    }
}

/// Whether the XMSS account of `keys` is part way through a rotation to
/// `next_key`: the move to it landed, and its `Initialize` has not
/// ([`WalletAccount::Rotating`]). Sending that rotation again
/// ([`rotate`]) then finishes it.
pub async fn rotating_to(
    rpc: &dyn SolanaRpc,
    keys: &WalletKeys,
    next_key: &[u8],
) -> Result<bool, FlowError> {
    let read = read_wallet_accounts(rpc, std::slice::from_ref(keys))
        .await?
        .into_iter()
        .next();
    let Some(WalletAccount::Rotating { to }) = read else {
        return Ok(false);
    };
    Ok(commitment(SchemeId::Xmss, next_key).is_ok_and(|next| next == to))
}

/// What is said of an XMSS account part way through its rotation, when the
/// next key that finishes it is not at hand.
const ROTATING: &str = "Its account is part way through a rotation: its key signed the move to its next key, and the transaction that gives the account that key has not landed. Press Finish rotation in its Settings, on the device that signed it or the one it was given to.";

/// What the chain says of the XMSS account of an account's number whose
/// first key is `first_key`, before its wallet is added
/// (`wallet_core::vector::xmss_arrival`), and the account's state when it
/// is there, which the wallet takes once added
/// (`wallet_core::vector::adopt_account_state`): the key it holds, which a
/// wallet made from the account's seed finds among its keys, and where its
/// nonce and leaves are. Read as the Wallets list reads it. A node that does
/// not answer is [`FlowError::Rpc`]: the caller says the chain was not
/// checked.
pub async fn read_xmss_chain(
    rpc: &dyn SolanaRpc,
    first_key: &[u8],
) -> Result<(XmssChain, Option<AccountState>), FlowError> {
    let keys = WalletKeys::new(SchemeId::Xmss, first_key).map_err(FlowError::refused)?;
    let account = keys.account;
    let read = read_wallet_accounts(rpc, std::slice::from_ref(&keys))
        .await?
        .into_iter()
        .next();
    let chain = XmssChain::of(
        Some(read.as_ref().unwrap_or(&WalletAccount::Absent)),
        first_key,
    );
    let state = match (&chain, &read) {
        (XmssChain::Holds { .. }, Some(WalletAccount::Ready(found))) => {
            Some(account_state(&account, found, first_key))
        }
        _ => None,
    };
    Ok((chain, state))
}

/// How many of an account's transactions that succeeded are read in full,
/// newest first, for the one that moved it to the key it holds
/// ([`read_move_proof`]), when no transaction sent from this device shows
/// it. Anyone can name the account in a transaction of their own, so more
/// than this many since the move hide it from the search: the key then
/// comes in restored, which costs a rotation, never a leaf.
pub const MOVE_SEARCH: usize = 100;

/// How many of an account's transactions are listed in one request.
pub const MOVE_PAGE: usize = 50;

/// How many of an account's transactions are listed at most, those that
/// failed included, before the search gives up.
pub const MOVE_LISTED: usize = 1000;

/// Which signature moved the XMSS account `state` describes to the key it
/// holds, as a proof for the device that holds the key
/// (`wallet_core::vector::moved_by_own_signature`). `None` when the key has
/// signed since it moved, when the proof would show nothing, or when no
/// transaction read shows the move.
///
/// The transactions this device sent that move the account to that key
/// (`sent_here`, from its history) are read first, each by its signature:
/// the device that sent the move, or the online companion that sent it for
/// the device that holds the key, finds it however many transactions came
/// after it. Then the account's transactions, newest first, in pages of
/// [`MOVE_PAGE`]: up to [`MOVE_SEARCH`] that succeeded are read in full, of
/// at most [`MOVE_LISTED`] listed. A node that cannot list or read them is
/// an error: nothing is taken from no answer.
pub async fn read_move_proof(
    rpc: &dyn SolanaRpc,
    state: &AccountState,
    sent_here: &[TxId],
) -> Result<Option<MoveProof>, FlowError> {
    if state.leaf_floor != 0 {
        return Ok(None);
    }
    let account = Pubkey::new_from_array(state.account);
    find_landed(rpc, &account, sent_here, |landed| {
        move_proof(&landed.wire, state)
    })
    .await
}

/// What `find` says of the first transaction it recognises, among those that
/// landed without failing: the ones `sent_here`, each asked for by its
/// signature, then those that name `account`, newest first, as far back as
/// [`MOVE_SEARCH`] and [`MOVE_LISTED`] go.
pub(crate) async fn find_landed<T>(
    rpc: &dyn SolanaRpc,
    account: &Pubkey,
    sent_here: &[TxId],
    find: impl Fn(&LandedTx) -> Option<T>,
) -> Result<Option<T>, FlowError> {
    let found_in = |landed: Option<LandedTx>| {
        landed
            .filter(|landed| landed.err.is_none())
            .and_then(|landed| find(&landed))
    };
    for signature in sent_here {
        let landed = rpc
            .get_landed_transaction(signature)
            .await
            .map_err(FlowError::Rpc)?;
        if let Some(found) = found_in(landed) {
            return Ok(Some(found));
        }
    }
    let (mut before, mut listed, mut read) = (None::<TxId>, 0, 0);
    while listed < MOVE_LISTED {
        let page = rpc
            .get_address_history(account, MOVE_PAGE, before.as_ref())
            .await
            .map_err(FlowError::Rpc)?;
        listed += page.len();
        for entry in &page {
            before = Some(entry.signature);
            if entry.err.is_some() || sent_here.contains(&entry.signature) {
                continue;
            }
            if read >= MOVE_SEARCH {
                return Ok(None);
            }
            read += 1;
            let landed = rpc
                .get_landed_transaction(&entry.signature)
                .await
                .map_err(FlowError::Rpc)?;
            if let Some(found) = found_in(landed) {
                return Ok(Some(found));
            }
        }
        if page.len() < MOVE_PAGE {
            break;
        }
    }
    Ok(None)
}

/// Whether the device that holds the key of an account whose state is
/// `state` needs a proof of the move that left it there: the account moved
/// from `created_with`, the key it was made with, and its key has not
/// signed since.
pub fn wants_move_proof(state: &AccountState, created_with: &[u8]) -> bool {
    state.leaf_floor == 0 && state.key != created_with
}

/// How an account's XMSS wallet comes in, once the chain was read and the
/// person asked, if they were: whether it is restored, with what to tell
/// them. `first` is how it came in before any question
/// (`wallet_core::vector::xmss_arrival`); `answer` theirs, `Some(true)`
/// for Yes, or not sure, and `None` when they were not asked; `again` the
/// chain read again as they answered, which a key in use since overrides;
/// `node` when this device has a node at all.
///
/// Nothing comes in fresh but on their No, and that only when the chain
/// read again could be read, or there is no node to read it: a node that
/// did not answer refuses it, nothing added.
pub fn xmss_answered(
    first: XmssArrival,
    answer: Option<bool>,
    again: Option<XmssArrival>,
    node: bool,
) -> Result<(bool, Option<String>), String> {
    let Some(restored) = answer else {
        return match first {
            XmssArrival::Restored(_) => Ok((true, None)),
            XmssArrival::Ask(_) => {
                Err("Answer whether another copy holds this wallet first.".into())
            }
        };
    };
    match again.unwrap_or(first) {
        XmssArrival::Restored(_) if !restored => Ok((
            true,
            Some(
                "What the chain shows of this account changed while you answered: another copy of its key used it, or set it up. So it comes in restored, and moves on to its next key before it signs anything else."
                    .to_string(),
            ),
        )),
        XmssArrival::Ask(XmssSeen::Unread) if !restored && node => Err(
            "The node did not answer, so the chain could not be checked again. Nothing was added: try again."
                .into(),
        ),
        _ => Ok((restored, None)),
    }
}

/// [`read_account_state`] twice, `pause` apart, for a signature that would
/// spend what cannot be had back: a leaf of an XMSS key kept for
/// recovering it. Refused unless both reads agree on the nonce, the key and
/// the leaves used, since an account that changes as it is read, or a node
/// that answers one thing then another, would have it signed at a state
/// that does not hold.
pub async fn read_account_state_steady(
    rpc: &dyn SolanaRpc,
    keys: &WalletKeys,
    pause: impl std::future::Future<Output = ()>,
) -> Result<AccountState, FlowError> {
    let first = read_account_state(rpc, keys).await?;
    pause.await;
    let second = read_account_state(rpc, keys).await?;
    if first != second {
        return Err(FlowError::refused(unsteady(&first, &second)));
    }
    Ok(first)
}

/// Why two reads of an account a moment apart are not taken.
fn unsteady(first: &AccountState, second: &AccountState) -> String {
    let mut differ = Vec::new();
    if first.nonce != second.nonce {
        differ.push("its nonce");
    }
    if first.key != second.key {
        differ.push("its key");
    }
    if first.leaf_floor != second.leaf_floor {
        differ.push("the leaves used");
    }
    if differ.is_empty() {
        differ.push("what it holds");
    }
    format!(
        "The node gave two different answers for this account a moment apart ({}). Either a transaction of it is landing now, or the node cannot be relied on. Nothing was signed: wait a little and try again, and if it keeps happening, use a node you trust.",
        differ.join(", ")
    )
}

/// What creating an account of a scheme costs its payer, in lamports, as the
/// node prices rent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InitializeCost {
    /// Rent for the complete account, which stays in it and comes back when
    /// it is closed.
    pub rent: u64,
    /// Transactions that create it, each with its fee: one for every scheme
    /// but MAYO-2, whose account takes six.
    pub transactions: usize,
}

/// What [`initialize`] for `scheme` costs its payer.
pub async fn initialize_cost(
    rpc: &dyn SolanaRpc,
    scheme: SchemeId,
) -> Result<InitializeCost, RpcError> {
    let rent = rpc.get_rent_exemption(scheme.account_len()).await?;
    Ok(InitializeCost {
        rent,
        transactions: scheme.initialize_transactions(None).len(),
    })
}

/// The rent of a Vector account, and what its address holds toward it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreationRent {
    /// Rent for the complete account, as the node prices it. It stays in the
    /// account and comes back when the wallet is closed.
    pub rent: u64,
    /// What the account's address holds already: what the transactions
    /// that landed paid, or SOL sent there before it was created.
    pub holds: u64,
}

impl CreationRent {
    /// What the payer still pays toward the rent: never below nothing.
    pub fn owed(&self) -> u64 {
        self.rent.saturating_sub(self.holds)
    }
}

/// The rent of the account at `account`, of `scheme`, and what it holds
/// toward it, in one read of its balance and one of the rent: not its data.
pub async fn creation_rent(
    rpc: &dyn SolanaRpc,
    scheme: SchemeId,
    account: &Pubkey,
) -> Result<CreationRent, RpcError> {
    let rent = rpc.get_rent_exemption(scheme.account_len()).await?;
    let holds = rpc
        .get_lamports(std::slice::from_ref(account))
        .await?
        .into_iter()
        .next()
        .flatten()
        .unwrap_or(0);
    Ok(CreationRent { rent, holds })
}

/// Where the account of a Vector wallet stands, for creating it.
#[derive(Clone, Debug, PartialEq)]
pub enum InitializeState {
    /// The program has no account there: [`initialize`] creates it. SOL
    /// someone sent to the address first stays in it, and the payer funds
    /// only what the rent still lacks.
    Absent,
    /// The program began to create it for this key and scheme and not every
    /// `Initialize` landed: [`initialize`] goes on with it, in `left`
    /// transactions as planned now ([`transactions_left`]).
    Unfinished { left: usize },
    /// It is a complete account of this wallet: nothing to create.
    Created,
    /// Something else is there, and [`initialize`] would fail on it or do
    /// someone else's work: an account moved to another scheme or key,
    /// finished or not, or one another program owns. Why, in words for the
    /// person.
    Unusable(String),
}

/// Where the account of the Vector wallet of `keys` stands on the node.
pub async fn initialize_state(
    rpc: &dyn SolanaRpc,
    keys: &WalletKeys,
) -> Result<InitializeState, FlowError> {
    let scheme = keys.scheme;
    let raw = rpc.get_account(&keys.account).await?;
    Ok(match keys.read(raw.as_ref()) {
        WalletAccount::Absent => InitializeState::Absent,
        WalletAccount::Unfinished { len } => InitializeState::Unfinished {
            left: transactions_left(scheme, Some(len)),
        },
        // The key's first `Initialize` finishes a move to it, as it creates
        // a new account.
        WalletAccount::Committed => InitializeState::Unfinished {
            left: transactions_left(scheme, None),
        },
        WalletAccount::Ready(_) => InitializeState::Created,
        WalletAccount::Rotating { .. } => InitializeState::Unusable(ROTATING.to_string()),
        WalletAccount::Moved { now } => InitializeState::Unusable(moved(scheme, now).to_string()),
        WalletAccount::Unusable(error) => InitializeState::Unusable(error.to_string()),
    })
}

/// The transactions still to come for an account of `scheme` of `len`
/// bytes (`None`: none yet), as [`SchemeId::initialize_transactions`] plans
/// them now. It counts what is left only: how many transactions made the
/// account so far is not in it, since a creation sent one `Initialize` a
/// transaction leaves the lengths two a transaction does. Should the node
/// say two no longer fit in one, [`initialize_step`] plans more.
pub fn transactions_left(scheme: SchemeId, len: Option<usize>) -> usize {
    scheme.initialize_transactions(len).len()
}

/// What a creation run sent so far ([`initialize_step`]): how many of its
/// transactions landed, whether it began with no account at all, and the
/// account's length its last one left ([`InitializeStep::to_len`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoFar {
    pub landed: usize,
    pub from_nothing: bool,
    pub at: usize,
}

/// One transaction of the creation of a Vector account, ready for the Sign
/// screen: transaction `step` of the `of` this run sends, and the block
/// height its blockhash lasts to.
///
/// They are counted from where the run began: the ones it landed, and the
/// ones left as planned now. Those that landed before it are not counted,
/// since the account's length does not say how many there were: a run that
/// began part way says it `finishes` the account, and so does one the chain
/// went past: a transaction it did not send landed too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InitializeStep {
    pub prepared: Prepared,
    pub step: usize,
    pub of: usize,
    /// The run began with an account already part way created, or the
    /// chain has more of it than the run sent.
    pub finishes: bool,
    pub height: u64,
    /// The account's length it was built from: `None` when there was none.
    /// Once it lands the chain has more ([`landed_past`]).
    pub from_len: Option<usize>,
    /// The account's length once it lands.
    pub to_len: usize,
}

/// The next transaction that creates the Vector account of `key` under
/// `scheme`, paid by `payer`, as the chain has the account now: the first
/// of the transactions still to come ([`SchemeId::initialize_transactions`]).
/// `so_far` is what the run it goes on with sent ([`InitializeStep`]):
/// `None` for the first of a run.
/// `None` when the account is complete. Refused when something else is
/// there ([`InitializeState::Unusable`]).
///
/// It is planned from the chain every time, and nothing is kept between
/// two: an account whose `Initialize`s did not all land, sent from here or
/// begun by anyone else for this key, goes on from its length. Only `payer`
/// signs, and no key does: every `Initialize` after the first carries no
/// key, and a continued account takes none.
///
/// An ML-DSA-44 account is one transaction of three `Initialize`s, about
/// 1.1M CU; a MAYO-2 account six, of two `Initialize`s each and the last of
/// three, up to about 1.21M CU each.
pub async fn initialize_step(
    rpc: &dyn SolanaRpc,
    payer: Pubkey,
    keys: &WalletKeys,
    so_far: Option<SoFar>,
) -> Result<Option<InitializeStep>, FlowError> {
    initialize_step_for(rpc, payer, keys, so_far, &TypedSigners::new()).await
}

/// [`initialize_step`], for a `payer` that may be one of the typed signers
/// of `typed`, the vault's: its transaction is then a v2 one (SIMD-0759),
/// which that key signs itself.
pub async fn initialize_step_for(
    rpc: &dyn SolanaRpc,
    payer: Pubkey,
    keys: &WalletKeys,
    so_far: Option<SoFar>,
    typed: &TypedSigners,
) -> Result<Option<InitializeStep>, FlowError> {
    let (account, scheme, key) = (keys.account, keys.scheme, keys.key.as_slice());
    let raw = rpc.get_account_heads(&[account], HEAD_LEN).await?;
    let raw = raw.into_iter().next().flatten();
    let mut committed = false;
    let len = match keys.read_head(raw.as_ref().map(|(raw, len)| (raw, *len))) {
        // A wallet moved here has its account still: one closed since is
        // gone, and no `Initialize` makes it again for this key.
        WalletAccount::Absent if keys.origin.is_some() => {
            return Err(FlowError::refused(
                "This wallet's account is not on this cluster. It was moved to the key it signs with now, so no Initialize of that key creates it again.",
            ))
        }
        WalletAccount::Absent => None,
        // A `Migrate` named this key: its first `Initialize` carries it, as
        // a new account's does, and completes the account the same way.
        WalletAccount::Committed => {
            committed = true;
            None
        }
        WalletAccount::Unfinished { len } => Some(len),
        WalletAccount::Ready(_) => return Ok(None),
        WalletAccount::Rotating { .. } => return Err(FlowError::refused(ROTATING)),
        WalletAccount::Moved { now } => return Err(FlowError::refused(moved(scheme, now))),
        WalletAccount::Unusable(error) => return Err(FlowError::refused(error)),
    };
    let budget = ComputeBudgetSpec {
        cu_limit: scheme.initialize_cu(),
        ..ComputeBudgetSpec::default()
    };
    let rent = rpc.get_rent_exemption(scheme.account_len()).await?;
    let (blockhash, height) = rpc.get_latest_blockhash_with_height().await?;
    let planned = |per: usize| -> Result<_, FlowError> {
        let instructions = initialize_at(&payer, &account, scheme, key, len, per)
            .map_err(FlowError::refused)?
            .into_iter()
            .next()
            .ok_or_else(|| FlowError::refused("there is nothing left to create"))?;
        compile_for_signers(
            payer,
            instructions,
            None,
            Some(blockhash),
            budget.clone(),
            typed,
        )
        .map_err(FlowError::refused)
    };
    let mut per = scheme.initializes_per_transaction();
    let mut compiled = planned(per)?;
    // Several `Initialize`s a transaction were measured to fit. Should the
    // node say they no longer do, each goes alone: the plan goes on from the
    // account's length either way. A node that cannot simulate changes
    // nothing: the Sign screen simulates it again.
    if per > 1 && runs_out_of_compute(rpc, &compiled.wire).await {
        per = 1;
        compiled = planned(per)?;
    }
    let base = len.unwrap_or(HEADER_LEN + scheme.initial_key_len());
    let plan = scheme.initialize_transactions_of(len, per);
    let to_len = base
        + scheme
            .initialize_appends(len)
            .iter()
            .take(plan.first().copied().unwrap_or(0))
            .sum::<usize>();
    let so_far = so_far.unwrap_or(SoFar {
        landed: 0,
        from_nothing: len.is_none() && !committed,
        at: base,
    });
    let left = plan.len();
    let step = so_far.landed + 1;
    let of = so_far.landed + left;
    // A transaction the run did not send landed as well (another device's,
    // or the same step signed twice): the run counts only its own, so it
    // finishes the account rather than create it.
    let finishes = !so_far.from_nothing || len.is_some_and(|len| len > so_far.at);
    let verb = if finishes { "finish" } else { "create" };
    let wallet = system_pda(&account);
    let mut note = wallet_core::Phrase::default();
    if of > 1 {
        note = note.t(format!("Transaction {step} of the {of} that {verb}"));
    } else if finishes {
        note = note.t("This finishes");
    } else {
        note = note.t("This creates");
    }
    note = note
        .t(" the Vector account ")
        .a(account)
        .t(", which keeps the key and nonce of the wallet at ")
        .a(wallet)
        .t(format!(
            ". The fee payer pays {} and the account's rent, {} for the whole account, which stays in it and comes back when the wallet is closed. What the wallet already holds stays where it is.",
            if of > 1 { "each one's fee" } else { "the fee" },
            format_sol(rent)
        ));
    if per < scheme.initializes_per_transaction() {
        note = note.t(
            " The node says two of its steps no longer fit in one transaction's compute, so each goes in a transaction of its own.",
        );
    }
    if of > 1 || finishes {
        note = note.t(match left {
            1 => " This is the last: once it lands the wallet can sign.".to_string(),
            _ => format!(
                " Until the last lands the wallet cannot sign. Each goes on from what the chain has, so if one stops, Initialize in the wallet's Settings goes on from there. {} after this one.",
                counted(left - 1, "transaction")
            ),
        });
    }
    Ok(Some(InitializeStep {
        prepared: Prepared {
            wire: compiled.wire,
            note,
        },
        step,
        of,
        finishes,
        height,
        from_len: len,
        to_len,
    }))
}

/// The node has the account of `key` under `scheme` past `len` bytes, the
/// length a creation step was built from ([`InitializeStep::from_len`]):
/// longer, or finished. A node that still has it as it was has not caught
/// up with the step that landed, and planning again from it would offer
/// the same step. Anything that is not this key's creation answers true:
/// planning again says what it is.
pub async fn landed_past(
    rpc: &dyn SolanaRpc,
    keys: &WalletKeys,
    len: Option<usize>,
) -> Result<bool, FlowError> {
    let raw = rpc.get_account_heads(&[keys.account], HEAD_LEN).await?;
    let raw = raw.into_iter().next().flatten();
    Ok(
        match keys.read_head(raw.as_ref().map(|(raw, len)| (raw, *len))) {
            WalletAccount::Absent | WalletAccount::Committed => false,
            WalletAccount::Unfinished { len: now } => Some(now) > len,
            WalletAccount::Ready(_)
            | WalletAccount::Rotating { .. }
            | WalletAccount::Moved { .. }
            | WalletAccount::Unusable(_) => true,
        },
    )
}

/// The node says `wire` would stop for want of compute. Anything else,
/// including a node that cannot simulate, is not.
async fn runs_out_of_compute(rpc: &dyn SolanaRpc, wire: &[u8]) -> bool {
    let request = wallet_core::simulate::SimulationRequest {
        wire: wire.to_vec(),
        replace_recent_blockhash: true,
        watched: Vec::new(),
    };
    let Ok(reply) = rpc.simulate(&request).await else {
        return false;
    };
    let said = |text: &str| {
        text.contains("ComputationalBudgetExceeded")
            || text.contains("exceeded CUs meter")
            || text.contains("Computational budget exceeded")
    };
    reply.err.as_ref().is_some_and(|err| said(&err.to_string()))
        || (reply.err.is_some() && reply.logs.iter().any(|line| said(line)))
}

/// The next transaction that creates the Vector account of `key` under
/// `scheme`, paid by `payer` ([`initialize_step`]): the only one for every
/// scheme but MAYO-2. Refused when the account is complete. The address is
/// derived here so the caller can check it matches the wallet.
pub async fn initialize(
    rpc: &dyn SolanaRpc,
    payer: Pubkey,
    keys: &WalletKeys,
) -> Result<Prepared, FlowError> {
    initialize_step(rpc, payer, keys, None)
        .await?
        .map(|step| step.prepared)
        .ok_or_else(|| FlowError::refused("this Vector account is already initialized"))
}

/// The transaction that moves the Vector account of the XMSS wallet of
/// `keys` to the key `rotation` names, paid by `payer`. The device that
/// holds the key signed it at each nonce the account may be at. The one the
/// account holds now is written in and checked against its key: a
/// `Verify` at the leaf the signature carries, the `Advance`, and the
/// account's `Migrate` to the next key ([`build_rotation`]).
///
/// The move takes two transactions: the next key's `Initialize` gives the
/// account that key, and it cannot ride in the first, whose signature would
/// then cover its payer. Once the first landed, this gives that
/// `Initialize` instead, so the same rotation sent again finishes it.
pub async fn rotate(
    rpc: &dyn SolanaRpc,
    payer: Pubkey,
    keys: &WalletKeys,
    rotation: &KeyRotation,
) -> Result<Prepared, FlowError> {
    rotate_for(rpc, payer, keys, rotation, &TypedSigners::new()).await
}

/// [`rotate`], for a `payer` that may be one of the typed signers of
/// `typed`: see [`initialize_step_for`].
pub async fn rotate_for(
    rpc: &dyn SolanaRpc,
    payer: Pubkey,
    keys: &WalletKeys,
    rotation: &KeyRotation,
    typed: &TypedSigners,
) -> Result<Prepared, FlowError> {
    let (account, scheme, key) = (keys.account, keys.scheme, keys.key.as_slice());
    if rotation.account != account.to_bytes() || rotation.verifier != scheme.verifier().to_bytes() {
        return Err(FlowError::refused(
            "this rotation is for another account than this wallet's",
        ));
    }
    if scheme != SchemeId::Xmss {
        return Err(FlowError::refused(
            "a key of this scheme never changes, so its account has no next key to move to",
        ));
    }
    let read = rpc.get_accounts(&[account, CLOCK_SYSVAR]).await?;
    let mut read = read.into_iter();
    let (raw, clock) = (read.next().flatten(), read.next().flatten());
    let held = match keys.read(raw.as_ref()) {
        WalletAccount::Ready(held) => held,
        WalletAccount::Rotating { to } => {
            let next =
                commitment(SchemeId::Xmss, &rotation.next_key).map_err(FlowError::refused)?;
            if to != next {
                return Err(FlowError::refused(
                    "the account is part way through a move to another key than this rotation's, so this rotation cannot land",
                ));
            }
            return finish_rotation(rpc, payer, keys, &rotation.next_key).await;
        }
        WalletAccount::Absent => {
            return Err(FlowError::refused(
                "this account is not initialized on this cluster",
            ))
        }
        WalletAccount::Unfinished { .. } | WalletAccount::Committed => {
            return Err(FlowError::refused(
                "this account is part way created on this cluster: Initialize finishes it",
            ))
        }
        WalletAccount::Moved { now } => return Err(FlowError::refused(moved(scheme, now))),
        WalletAccount::Unusable(error) => return Err(FlowError::refused(error)),
    };
    held.check_for_of(scheme, key, keys.origin())
        .map_err(FlowError::refused)?;
    if held.holds(&rotation.next_key) {
        return Err(FlowError::refused(
            "the account already holds this key: the rotation has landed",
        ));
    }
    // The program moves no account in the slot it was created or moved in.
    let slot = clock
        .filter(|clock| clock.owner == SYSVAR_OWNER)
        .and_then(|clock| Some(u64::from_le_bytes(clock.data.get(..8)?.try_into().ok()?)))
        .ok_or_else(|| FlowError::refused("The node did not say which slot it is at."))?;
    if held.created >= slot {
        return Err(FlowError::refused(
            "the account was created or moved in the slot the cluster is at, and the program refuses to move it again in that slot. Try again in a moment.",
        ));
    }
    let signed = rotation
        .signed
        .iter()
        .find(|signed| signed.nonce == held.nonce)
        .ok_or_else(|| {
            FlowError::refused(
                "it was signed at nonces this account is not at. The account acted after it was made, or the device that made it missed a transaction. Make the rotation again there, after it signs the transaction this device sends next.",
            )
        })?;
    // The signature carries its leaf: the `Verify` moves the account to the
    // one after it.
    let leaf = xmss_signature_leaf(&signed.signature)
        .ok_or_else(|| FlowError::refused("its signature is not an XMSS signature"))?;
    let update = xmss_update(leaf.saturating_add(1));
    let message = rotation_message(account, &update, &rotation.next_key, &held.nonce)
        .map_err(FlowError::refused)?;
    let identity = held
        .identity()
        .ok_or_else(|| FlowError::refused("the account was not read whole"))?;
    verify(scheme, identity, &message, &update, &signed.signature).map_err(FlowError::refused)?;
    let instructions = build_rotation(
        account,
        &update,
        &rotation.next_key,
        &message,
        &signed.signature,
    )
    .map_err(FlowError::refused)?;
    let budget = ComputeBudgetSpec {
        cu_limit: Some(scheme.advance_cu() + scheme.migrate_cu()),
        ..ComputeBudgetSpec::default()
    };
    let (blockhash, _) = rpc.get_latest_blockhash_with_height().await?;
    let compiled = compile_for_signers(payer, instructions, None, Some(blockhash), budget, typed)
        .map_err(FlowError::refused)?;
    let note = wallet_core::Phrase::default()
        .t("This moves the Vector account ")
        .a(account)
        .t(" to its next key, as the device that holds the key signed it: transaction 1 of the 2 that rotate it. The second gives the account that key, and anyone may send it: sending this rotation again once this lands sends it. Until it lands nothing can sign for the account. The fee payer pays the fee, and nothing else changes.");
    Ok(Prepared {
        wire: compiled.wire,
        note,
    })
}

/// The transaction that finishes the rotation of the XMSS wallet of `keys`
/// to `next_key`, once the move landed: the next key's `Initialize`, which
/// gives it to the account the move left committed to it. It needs only
/// `payer`. Refused when the account is not part way to that key.
pub async fn finish_rotation(
    rpc: &dyn SolanaRpc,
    payer: Pubkey,
    keys: &WalletKeys,
    next_key: &[u8],
) -> Result<Prepared, FlowError> {
    let origin = keys
        .origin()
        .map(|(scheme, key)| (scheme, key.to_vec()))
        .unwrap_or_else(|| (keys.scheme, keys.key.clone()));
    let next = WalletKeys::moved(SchemeId::Xmss, next_key, origin).map_err(FlowError::refused)?;
    if next.account != keys.account {
        return Err(FlowError::refused(
            "this rotation is for another account than this wallet's",
        ));
    }
    let step = initialize_step(rpc, payer, &next, None)
        .await?
        .ok_or_else(|| {
            FlowError::refused("the account already holds this key: the rotation has landed")
        })?;
    let note = wallet_core::Phrase::default()
        .t("This finishes the rotation of the Vector account ")
        .a(keys.account)
        .t(": transaction 2 of the 2 that rotate it. It gives the account the next key, which the move that landed named, and from then on only that key signs for it. The fee payer pays the fee.");
    Ok(Prepared {
        wire: step.prepared.wire,
        note,
    })
}

/// The Clock sysvar, whose first eight bytes are the slot and whose bytes
/// 32 to 40 are the unix time, and the owner every sysvar has.
const CLOCK_SYSVAR: Pubkey = Pubkey::from_str_const("SysvarC1ock11111111111111111111111111111111");
const SYSVAR_OWNER: Pubkey = Pubkey::from_str_const("Sysvar1111111111111111111111111111111111111");

/// What the chain says of a Vector wallet's account, for closing it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseAccount {
    /// The node has no account there: it was never created on this
    /// cluster, or it is closed.
    Missing,
    /// The program began to create the account for this wallet and not
    /// every `Initialize` landed. Initialize finishes it, and then it can be
    /// closed.
    Unfinished,
    /// An XMSS account part way through its rotation: the move to the next
    /// key landed and that key's `Initialize` has not. Sending the rotation
    /// again finishes it, and then it can be closed.
    Rotating,
    /// Something is there that is not this wallet's account and never will
    /// be: an account another program owns, or of another key.
    Other,
    /// The program's `Migrate` moved the account, finished or not, to a key
    /// this wallet does not hold: of the scheme `now` (`None`: one this
    /// build does not know), which may be the wallet's own scheme.
    Migrated {
        /// The wallet's scheme.
        was: SchemeId,
        now: Option<SchemeId>,
    },
    /// Created in the slot the cluster is at. The program refuses to close
    /// it until a later one.
    CreatedNow { slot: u64 },
    /// It can be closed, and `rent`, everything it holds, goes to the
    /// receiver.
    Open { rent: u64 },
}

/// What still has to happen before a Vector wallet can be closed: whether
/// its account can be, and what the wallet's address still holds. Once the
/// account is closed nothing can sign as the address until the account is
/// created again, so whatever is left there is stuck.
#[derive(Clone, Debug, PartialEq)]
pub struct CloseReady {
    /// The program's account, which the close removes.
    pub account: Pubkey,
    /// The wallet's address, the account's system PDA.
    pub address: Pubkey,
    pub state: CloseAccount,
    /// SOL at the wallet's address, in lamports.
    pub lamports: u64,
    /// Token accounts of either token program the address owns.
    pub tokens: Vec<Held>,
    /// Stake accounts the address is the staker or withdrawer of.
    pub stakes: Vec<StakeAccount>,
    /// Why stake accounts could not be listed, when they could not. A close
    /// is refused then: nothing says there are none.
    pub stakes_unread: Option<String>,
    /// System nonce accounts the address is the authority of.
    pub nonces: Vec<NonceHeld>,
    /// Why nonce accounts could not be listed: many nodes refuse to list the
    /// System program's accounts. A close is not refused for it.
    pub nonces_unread: Option<String>,
}

impl CloseReady {
    /// The wallet's address holds nothing anyone could move out after the
    /// close, as far as the node could say.
    pub fn is_empty(&self) -> bool {
        self.lamports == 0
            && self.tokens.is_empty()
            && self.stakes.is_empty()
            && self.stakes_unread.is_none()
            && self.nonces.is_empty()
    }

    /// Why the wallet cannot be closed now, in words for the person: what
    /// is still there, or what the account is. `None` when it can.
    pub fn refusal(&self) -> Option<String> {
        let account = match self.state {
            CloseAccount::Missing => {
                return Some(format!(
                    "The Vector account {} is not on this cluster: it was never created, or it is closed already.",
                    self.account
                ))
            }
            CloseAccount::Unfinished => {
                return Some(format!(
                    "The Vector account {} is still being created: not every Initialize of it has landed. Initialize it in this wallet's settings, which finishes it, and then it can be closed.",
                    self.account
                ))
            }
            CloseAccount::Rotating => {
                return Some(format!(
                    "The Vector account {} is part way through a rotation to its next key. Press Finish rotation in its Settings, and then it can be closed.",
                    self.account
                ))
            }
            CloseAccount::Other => {
                return Some(format!(
                    "{} is not a Vector account of this wallet, so it cannot be closed.",
                    self.account
                ))
            }
            CloseAccount::Migrated { was, now } => {
                return Some(format!(
                    "The Vector account {} was moved to {}, which this wallet does not hold, so it cannot close it.",
                    self.account,
                    match now {
                        Some(now) => now.key_after(was),
                        None => "a key of a scheme this build does not know".to_string(),
                    }
                ))
            }
            CloseAccount::CreatedNow { .. } => Some(
                "The account was created in the slot the cluster is at, and the program closes it only in a later one. Try again in a moment.".to_string(),
            ),
            CloseAccount::Open { .. } => None,
        };
        let mut left = Vec::new();
        if self.lamports > 0 {
            left.push(format_sol(self.lamports));
        }
        if !self.tokens.is_empty() {
            left.push(counted(self.tokens.len(), "token account"));
        }
        if !self.stakes.is_empty() {
            left.push(counted(self.stakes.len(), "stake account"));
        }
        if !self.nonces.is_empty() {
            left.push(counted(self.nonces.len(), "nonce account"));
        }
        let held = (!left.is_empty()).then(|| {
            format!(
                "The wallet's address {} still holds {}. Move everything out with Migrate wallet first: once the account is closed, nothing can move it.",
                self.address,
                listed(&left)
            )
        });
        let stakes = self.stakes_unread.as_ref().map(|why| {
            format!("The node could not list the stake accounts of {}, so nothing says it has none: {why}", self.address)
        });
        let words: Vec<String> = [account, held, stakes].into_iter().flatten().collect();
        (!words.is_empty()).then(|| words.join(" "))
    }
}

/// "1 token account", "2 token accounts".
fn counted(count: usize, what: &str) -> String {
    if count == 1 {
        format!("1 {what}")
    } else {
        format!("{count} {what}s")
    }
}

/// "a", "a and b", "a, b and c".
fn listed(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What a close needs to know of the wallet that the chain does not say.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CloseKeys {
    /// The key the account was created with, which names it, or the one the
    /// program's `Migrate` gave it (then `origin` names it).
    pub key: Vec<u8>,
    /// The scheme and key the account was created with, when it was moved
    /// to `key` since.
    pub origin: Option<(SchemeId, Vec<u8>)>,
    /// This device's own count of the XMSS key it signs with: that key, and
    /// the lowest leaf of it the device may still sign with. It raises the
    /// chain's floor while the account holds that key, as the Sign screen's
    /// rebuild does.
    pub own_floor: Option<(Vec<u8>, u32)>,
}

impl CloseKeys {
    /// What `wallets` and the leaf marks of this device say of the Vector
    /// wallet `wallet`.
    pub fn of<M: VaultStore>(
        wallets: &[WalletRecord],
        marks: &LeafMarks<M>,
        wallet: WalletId,
    ) -> Result<Self, FlowError> {
        let record = wallets
            .iter()
            .find(|record| record.id == wallet)
            .ok_or_else(|| FlowError::refused("That wallet is not in the vault."))?;
        let settings = record.kind.vector_settings().ok_or_else(|| {
            FlowError::refused(format!("{} is not a Vector wallet.", record.label))
        })?;
        let own_floor = match settings.scheme {
            SchemeId::Xmss => record
                .vector_account()
                .and_then(|account| local_leaf_floor(wallets, marks, &account))
                .and_then(|floor| {
                    let signer = VectorSigner::from_record(wallets, wallet).ok()?;
                    Some((signer.key(), floor))
                }),
            SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Mayo2 => None,
        };
        Ok(Self {
            key: settings.key.to_vec(),
            origin: settings.origin.map(|(scheme, key)| (scheme, key.to_vec())),
            own_floor,
        })
    }
}

/// The Vector account a route acts through: its scheme and the program's
/// account. The wallet's address is the route's.
fn vector_of(route: &SigningRoute) -> Result<(SchemeId, Pubkey), FlowError> {
    match route.steps.first() {
        Some(RouteStep::Vector {
            scheme, account, ..
        }) => Ok((*scheme, *account)),
        Some(
            RouteStep::Squads { .. }
            | RouteStep::Programmatic { .. }
            | RouteStep::Key { .. }
            | RouteStep::DeviceKey { .. }
            | RouteStep::HeldKey { .. }
            | RouteStep::OutsideKey { .. },
        )
        | None => Err(FlowError::refused("That wallet is not a Vector wallet.")),
    }
}

/// [`CloseReady`], with the account as read and the slot and unix time the
/// cluster is at.
struct ReadForClose {
    ready: CloseReady,
    held: Option<VectorAccount>,
    slot: u64,
}

async fn read_for_close(
    rpc: &dyn SolanaRpc,
    route: &SigningRoute,
    keys: &WalletKeys,
) -> Result<ReadForClose, FlowError> {
    let (scheme, account) = vector_of(route)?;
    if keys.account != account || keys.scheme != scheme {
        return Err(FlowError::refused(
            "That key is not the one this Vector wallet signs with.",
        ));
    }
    let read = rpc.get_accounts(&[account, CLOCK_SYSVAR]).await?;
    let mut read = read.into_iter();
    let (raw, clock) = (read.next().flatten(), read.next().flatten());
    let clock = clock
        .filter(|clock| clock.owner == SYSVAR_OWNER)
        .and_then(|clock| {
            let field = |start: usize| clock.data.get(start..start + 8)?.try_into().ok();
            Some((
                u64::from_le_bytes(field(0)?),
                i64::from_le_bytes(field(32)?),
            ))
        });
    let (slot, unix_time) =
        clock.ok_or_else(|| FlowError::refused("The node did not say which slot it is at."))?;
    // The address is the program's PDA of the seed the wallet's key makes,
    // so an account there that holds another verifier or key is this one,
    // moved. SOL sent to the address before the account was created is no
    // account to close.
    let (state, held) = match keys.read(raw.as_ref()) {
        WalletAccount::Absent => (CloseAccount::Missing, None),
        WalletAccount::Unfinished { .. } | WalletAccount::Committed => {
            (CloseAccount::Unfinished, None)
        }
        WalletAccount::Rotating { .. } => (CloseAccount::Rotating, None),
        WalletAccount::Moved { now } => (CloseAccount::Migrated { was: scheme, now }, None),
        WalletAccount::Unusable(_) => (CloseAccount::Other, None),
        WalletAccount::Ready(held) if held.created >= slot => {
            (CloseAccount::CreatedNow { slot }, Some(held))
        }
        WalletAccount::Ready(held) => (
            CloseAccount::Open {
                rent: raw.as_ref().map_or(0, |raw| raw.lamports),
            },
            Some(held),
        ),
    };
    // What Migrate reads of the wallet, with itself as the destination: no
    // token account of it is needed, only what the wallet holds.
    let snapshot = migrate::read(rpc, route, route.address, unix_time).await?;
    let ready = CloseReady {
        account,
        address: route.address,
        state,
        lamports: snapshot.account.as_ref().map_or(0, |raw| raw.lamports),
        tokens: snapshot.tokens,
        stakes: snapshot.stakes,
        stakes_unread: snapshot.stakes_unread,
        nonces: snapshot.nonces,
        nonces_unread: snapshot.nonces_unread,
    };
    Ok(ReadForClose { ready, held, slot })
}

/// What still has to happen before the Vector wallet of `route`, of `keys`,
/// can be closed, as the chain says now. Nothing is built.
pub async fn close_ready(
    rpc: &dyn SolanaRpc,
    route: &SigningRoute,
    keys: &WalletKeys,
) -> Result<CloseReady, FlowError> {
    Ok(read_for_close(rpc, route, keys).await?.ready)
}

impl CloseKeys {
    /// What reads the account of the wallet whose scheme now is `scheme`.
    fn wallet_keys(&self, scheme: SchemeId) -> Result<WalletKeys, FlowError> {
        match &self.origin {
            None => WalletKeys::new(scheme, &self.key),
            Some(origin) => WalletKeys::moved(scheme, &self.key, origin.clone()),
        }
        .map_err(FlowError::refused)
    }
}

/// The transaction that closes the Vector account of the wallet of `route`
/// and sends its rent to `receiver`, paid by the route's fee payer: a
/// `Verify` and an `Advance` for the account, then a `Passthrough` signing as
/// the account around the program's `Close`, ready for the wallet's key to
/// sign.
///
/// It is built only when the chain says the account is there, complete and
/// not created in this slot, and the wallet's address holds no SOL, no token
/// account, no stake account and no nonce account. Anything else is refused
/// with what is still there ([`CloseReady::refusal`]). The nonce and the
/// key the account holds are read from the chain, and what its `Verify`
/// names next is worked out as the Sign screen's rebuild does it.
pub async fn close(
    rpc: &dyn SolanaRpc,
    route: &SigningRoute,
    keys: &CloseKeys,
    receiver: Pubkey,
) -> Result<Prepared, FlowError> {
    let (scheme, account) = vector_of(route)?;
    let Some((_, payer)) = route.fee_payer else {
        return Err(FlowError::NoFeePayer);
    };
    if receiver == account || receiver == route.address {
        return Err(FlowError::refused(
            "The rent cannot go to the wallet's own address or to its account: both are gone or stuck once the account is closed. Choose another address to receive it.",
        ));
    }
    let read = read_for_close(rpc, route, &keys.wallet_keys(scheme)?).await?;
    if let Some(why) = read.ready.refusal() {
        return Err(FlowError::Refused(why));
    }
    // Read for this wallet's key: complete, of its scheme, and holding the
    // key when the scheme's never changes.
    let (Some(held), CloseAccount::Open { rent }) = (read.held, read.ready.state) else {
        return Err(FlowError::refused(
            "This account cannot be closed now. Read it again.",
        ));
    };
    let update = verify_update(scheme, &held, keys, false)?;
    let wrap = VectorWrap {
        account,
        scheme,
        nonce: held.nonce,
        update,
    };
    let (blockhash, _) = rpc.get_latest_blockhash_with_height().await?;
    let wire = wrap_close_for_signers(&wrap, receiver, payer, blockhash, read.slot, &route.typed)
        .map_err(FlowError::refused)?;
    let note = wallet_core::Phrase::default()
        .t("This closes the Vector account ")
        .a(account)
        .t(format!(" and sends its rent, {}, to ", format_sol(rent)))
        .a(receiver)
        .t(". The wallet's address ")
        .a(route.address)
        .t(" holds nothing, and nothing can sign as it again until the account is created again. The fee payer pays the fee.");
    Ok(Prepared { wire, note })
}

/// `note`, then the key a Vector account is moved to: " to a Falcon-512
/// key (SHA-256 1a2b3c4d…)." An ML-DSA-44 key is named by the address it
/// signs for itself, as its wallet is, and never by its hash.
fn moved_to_key(note: wallet_core::Phrase, scheme: SchemeId, key: &[u8]) -> wallet_core::Phrase {
    match scheme.key_address(key) {
        Some(own) => note
            .t(format!(
                " to the {} key whose own address is ",
                scheme.label()
            ))
            .a(own)
            .t("."),
        None => note.t(format!(
            " to a {} key (SHA-256 {}…).",
            scheme.label(),
            &scheme.show_key(key)[..8]
        )),
    }
}

/// The transaction that moves the Vector account of the wallet of `route`
/// to `key` of `scheme` with the program's `Migrate`, paid by the route's
/// fee payer: a `Verify` and an `Advance` signed by the key the account
/// holds now, then a `Passthrough` signing as the account around the
/// `Migrate` ([`wrap_migrate`]). `keys` is what the wallet's record says,
/// as for a close.
///
/// The address, its SOL, tokens and stake stay where they are; only the
/// key that signs for them changes. The account's nonce is cleared until
/// its new identity is complete: at once for Ed25519, Falcon-512 and XMSS,
/// and after the `Initialize`s with no key that follow for ML-DSA-44 and
/// MAYO-2, which Initialize in the wallet's Settings sends once the wallet
/// has taken the key.
///
/// Built only when the chain has the wallet's account complete, holding
/// the key the wallet signs with, and not created or moved in the slot the
/// cluster is at; a move to the key it holds already is refused. The new key
/// signs nothing here: the caller names one this vault holds
/// (`VaultData::migration_targets`), since a key nobody has loses the
/// account.
pub async fn migrate(
    rpc: &dyn SolanaRpc,
    route: &SigningRoute,
    keys: &CloseKeys,
    scheme: SchemeId,
    key: &[u8],
) -> Result<Prepared, FlowError> {
    let (now, account) = vector_of(route)?;
    let Some((_, payer)) = route.fee_payer else {
        return Err(FlowError::NoFeePayer);
    };
    let wallet = keys.wallet_keys(now)?;
    if wallet.account != account {
        return Err(FlowError::refused(
            "That key is not the one this Vector wallet signs with.",
        ));
    }
    if now == scheme && keys.key == key {
        return Err(FlowError::refused(
            "The account already holds this key: choose another one to move it to.",
        ));
    }
    scheme.check_creatable(key).map_err(FlowError::refused)?;
    let read = rpc.get_accounts(&[account, CLOCK_SYSVAR]).await?;
    let mut read = read.into_iter();
    let (raw, clock) = (read.next().flatten(), read.next().flatten());
    let slot = clock
        .filter(|clock| clock.owner == SYSVAR_OWNER)
        .and_then(|clock| Some(u64::from_le_bytes(clock.data.get(..8)?.try_into().ok()?)))
        .ok_or_else(|| FlowError::refused("The node did not say which slot it is at."))?;
    let held = match wallet.read(raw.as_ref()) {
        WalletAccount::Ready(held) => held,
        WalletAccount::Absent => {
            return Err(FlowError::refused(
                "This wallet's account is not initialized on this cluster, so there is nothing to move. Initialize it first, or add a wallet of the other key instead.",
            ))
        }
        WalletAccount::Unfinished { .. } | WalletAccount::Committed => {
            return Err(FlowError::refused(
                "This wallet's account is part way created on this cluster. Press Initialize in its Settings to finish it, then move it.",
            ))
        }
        WalletAccount::Rotating { .. } => return Err(FlowError::refused(ROTATING)),
        WalletAccount::Moved { now: moved_to } => {
            return Err(FlowError::refused(moved(now, moved_to)))
        }
        WalletAccount::Unusable(error) => return Err(FlowError::refused(error)),
    };
    if held.created >= slot {
        return Err(FlowError::refused(
            "The account was created or moved in the slot the cluster is at, and the program refuses to move it again in that slot. Try again in a moment.",
        ));
    }
    let update = verify_update(now, &held, keys, true)?;
    let wrap = VectorWrap {
        account,
        scheme: now,
        nonce: held.nonce,
        update,
    };
    let rent = rpc.get_rent_exemption(scheme.account_len()).await?;
    let holds = raw.as_ref().map_or(0, |raw| raw.lamports);
    let (blockhash, _) = rpc.get_latest_blockhash_with_height().await?;
    let wire = wallet_core::relay::wrap_migrate_for_signers(
        &wrap,
        scheme,
        key,
        payer,
        blockhash,
        slot,
        &route.typed,
    )
    .map_err(FlowError::refused)?;
    let mut note = moved_to_key(
        wallet_core::Phrase::default()
            .t("This moves the Vector account ")
            .a(account),
        scheme,
        key,
    )
    .t(" The wallet's address ")
    .a(route.address)
        .t(format!(
            " and everything it holds stay where they are, and from then on only that key can act for them: the {} key that signs this no longer can. The fee payer pays the fee",
            now.label()
        ));
    note = match rent.checked_sub(holds).filter(|owed| *owed > 0) {
        Some(owed) => note.t(format!(
            " and {} more rent for the larger account, which stays in it and comes back when the wallet is closed.",
            format_sol(owed)
        )),
        None => note.t("."),
    };
    let later = scheme.initialize_count().saturating_sub(1);
    if later > 0 {
        note = note.t(format!(
            " Its account then takes {} more, each a transaction Initialize in the wallet's Settings sends, before it can sign again.",
            counted(later.div_ceil(scheme.initializes_per_transaction()), "transaction")
        ));
    }
    Ok(Prepared { wire, note })
}

/// The update the `Verify` of a close or a move carries, as the Sign
/// screen's rebuild works it out: for XMSS, the leaf after the lowest one
/// the key may sign with, which it signs with; nothing for the other
/// schemes. A key with few leaves left signs only a move to another key
/// (`moves`): a close is refused until Rotate key moved it.
fn verify_update(
    scheme: SchemeId,
    held: &VectorAccount,
    keys: &CloseKeys,
    moves: bool,
) -> Result<Option<Vec<u8>>, FlowError> {
    match scheme {
        SchemeId::Xmss => {
            let current = held
                .current_key()
                .map_or_else(|| keys.key.clone(), <[u8]>::to_vec);
            let own = keys
                .own_floor
                .as_ref()
                .filter(|(key, _)| *key == current)
                .map_or(0, |(_, floor)| *floor);
            let floor = held.next_leaf().unwrap_or(0).max(own);
            if moves {
                return floor
                    .checked_add(1)
                    .filter(|next| *next <= wallet_core::vector::XMSS_LEAVES)
                    .map(|next| Some(xmss_update(next).to_vec()))
                    .ok_or_else(|| {
                        FlowError::refused(wallet_core::vector::VectorError::TreeExhausted)
                    });
            }
            if must_rotate(floor) {
                return Err(FlowError::refused(
                    "This XMSS key has few leaves left, and those sign only a move to a new key. Press Rotate key and send that first, then close.",
                ));
            }
            xmss_keep(floor).map(Some).map_err(FlowError::refused)
        }
        SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Mayo2 => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wallet_core::vector::address;

    fn wk(scheme: SchemeId, key: &[u8]) -> WalletKeys {
        WalletKeys::new(scheme, key).unwrap()
    }
    use crate::testing::{
        mint_account, nonce_account, pk, stake_account, stake_history_account, token_account,
        FakeRpc,
    };
    use wallet_core::stake::{StakeRole, STAKE_HISTORY_ID};
    use wallet_core::{decode_v1_transaction, KeypairSigner, RawAccount, WalletSigner};

    /// A move to an ML-DSA-44 key names it by the address it signs for
    /// itself, as its wallet is named; any other post-quantum key by the
    /// start of its hash, as before.
    #[test]
    fn a_move_names_an_ml_dsa_44_key_by_its_address_never_its_hash() {
        let start = || wallet_core::Phrase::default().t("This moves it");
        let (key, _) = wallet_core::vector::new_mldsa44_authority();
        let own = SchemeId::MlDsa44.key_address(&key).unwrap();
        let said = moved_to_key(start(), SchemeId::MlDsa44, &key);
        assert_eq!(
            said,
            start()
                .t(" to the ML-DSA-44 key whose own address is ")
                .a(own)
                .t(".")
        );
        assert!(!said.plain().contains("SHA-256"), "{}", said.plain());

        let falcon = [7u8; 897];
        let hash = hex::encode(SchemeId::key_hash(&falcon));
        assert_eq!(
            moved_to_key(start(), SchemeId::Falcon512, &falcon).plain(),
            format!(
                "This moves it to a Falcon-512 key (SHA-256 {}…).",
                &hash[..8]
            )
        );
    }

    #[test]
    fn initialize_is_paid_by_the_fee_payer_and_names_the_account() {
        let rpc = FakeRpc::default();
        let payer = pk(2);
        let key = KeypairSigner::new_random();
        let bytes = key.pubkey().to_bytes();
        let account = address(&PROGRAM_ID, SchemeId::Ed25519, &bytes).unwrap();
        let made =
            pollster::block_on(initialize(&rpc, payer, &wk(SchemeId::Ed25519, &bytes))).unwrap();
        let tx = decode_v1_transaction(&made.wire).unwrap();
        assert_eq!(tx.fee_payer(), Some(payer));
        assert!(tx.accounts.iter().any(|meta| meta.pubkey == account));
        assert!(made.note.0.contains(&wallet_core::Part::Address(account)));
    }

    #[test]
    fn an_mldsa_account_is_three_initializes_signed_by_the_payer_alone() {
        let rpc = FakeRpc::default();
        let payer = pk(2);
        let (key, _) = wallet_core::vector::new_mldsa44_authority();
        let made =
            pollster::block_on(initialize(&rpc, payer, &wk(SchemeId::MlDsa44, &key))).unwrap();
        let tx = decode_v1_transaction(&made.wire).unwrap();
        assert_eq!(tx.fee_payer(), Some(payer));
        assert_eq!(tx.signers.len(), 1);
        assert!(!tx.signers[0].filled);
        assert_eq!(tx.instructions.len(), 3);
        assert!(tx.instructions.iter().all(|ix| ix.program_id == PROGRAM_ID));
        assert_eq!(tx.budget.compute_unit_limit, Some(1_400_000));
        // The others are one `Initialize`, under the limit any transaction
        // gets.
        for scheme in [SchemeId::Ed25519, SchemeId::Falcon512, SchemeId::Xmss] {
            let (key, _) = wallet_core::vector::new_held_key(scheme);
            let made = pollster::block_on(initialize(&rpc, payer, &wk(scheme, &key))).unwrap();
            let tx = decode_v1_transaction(&made.wire).unwrap();
            assert_eq!(tx.signers.len(), 1, "{scheme:?}");
            assert_eq!(tx.instructions.len(), 1, "{scheme:?}");
            assert_eq!(tx.budget.compute_unit_limit, Some(200_000), "{scheme:?}");
        }
    }

    /// The rent still owed is the rent less what the account holds, and
    /// never below nothing; an account not there owes all of it.
    #[test]
    fn creation_rent_owed_is_what_the_account_does_not_hold_yet() {
        let scheme = SchemeId::Mayo2;
        let key = vec![9u8; scheme.initial_key_len()];
        let account = address(&PROGRAM_ID, scheme, &key).unwrap();
        let rent =
            |rpc: &FakeRpc| pollster::block_on(creation_rent(rpc, scheme, &account)).unwrap();

        let none = rent(&FakeRpc::default());
        assert_eq!(
            (none.rent, none.holds, none.owed()),
            (2_282_880, 0, 2_282_880)
        );

        let mut held = unfinished_mayo2(&key, 20_000);
        held.lamports = 1_000_000;
        let part = rent(&FakeRpc::default().with_account(account, held.clone()));
        assert_eq!(part.owed(), 1_282_880);

        held.lamports = 9_000_000;
        let over = rent(&FakeRpc::default().with_account(account, held));
        assert_eq!(over.owed(), 0);
    }

    /// A MAYO-2 account of `key` as far as `len` bytes, its nonce not
    /// written: what the chain holds part way through its creation.
    fn unfinished_mayo2(key: &[u8], len: usize) -> RawAccount {
        use wallet_core::vector::{seed, HEADER_LEN};
        let mut data = vec![0u8; len];
        data[32..64].copy_from_slice(&seed(SchemeId::Mayo2, key));
        data[64..96].copy_from_slice(SchemeId::Mayo2.verifier().as_ref());
        crate::testing::vector_lens(&mut data, SchemeId::Mayo2);
        data[HEADER_LEN..HEADER_LEN + key.len()].copy_from_slice(key);
        RawAccount {
            lamports: 1,
            data,
            owner: PROGRAM_ID,
            executable: false,
            rent_epoch: 0,
        }
    }

    #[test]
    fn a_mayo2_account_is_created_a_transaction_at_a_time_from_where_the_chain_has_it() {
        let scheme = SchemeId::Mayo2;
        let (key, _) = wallet_core::vector::new_held_key(scheme);
        let account = address(&PROGRAM_ID, scheme, &key).unwrap();
        let payer = pk(2);
        let step = |rpc: &FakeRpc| {
            pollster::block_on(initialize_step(rpc, payer, &wk(scheme, &key), None)).unwrap()
        };

        // Nothing there, or only SOL someone sent: the first of six, with
        // the key, paid and signed by the payer alone.
        let funded = RawAccount {
            lamports: 5_000_000,
            data: Vec::new(),
            owner: wallet_core::SYSTEM_PROGRAM_ID,
            executable: false,
            rent_epoch: 0,
        };
        for rpc in [
            FakeRpc::default(),
            FakeRpc::default().with_account(account, funded),
        ] {
            let first = step(&rpc).unwrap();
            assert_eq!((first.step, first.of), (1, 6));
            let tx = decode_v1_transaction(&first.prepared.wire).unwrap();
            assert_eq!(tx.fee_payer(), Some(payer));
            assert_eq!(tx.signers.len(), 1);
            assert_eq!(tx.instructions.len(), 2);
            assert_eq!(tx.instructions[0].data.len(), 1 + 2 + 2928);
            assert_eq!(tx.instructions[1].data.len(), 1 + 2);
            assert_eq!(tx.budget.compute_unit_limit, Some(1_400_000));
            let words = first.prepared.note.plain();
            assert!(words.starts_with("Transaction 1 of the 6"), "{words}");
            assert!(
                words.contains("comes back when the wallet is closed"),
                "{words}"
            );
            assert!(words.contains("5 transactions after this one"), "{words}");
        }

        // Stopped after its second transaction, as found by a run that
        // begins there: the first of the four that finish it, with no key,
        // and as the state says. How many made it so far is not counted.
        let after_two = 112 + 2928 + 7 * 1024 + 3 * 10 * 1024;
        let rpc = FakeRpc::default().with_account(account, unfinished_mayo2(&key, after_two));
        let third = step(&rpc).unwrap();
        assert_eq!((third.step, third.of, third.finishes), (1, 4, true));
        assert!(
            third
                .prepared
                .note
                .plain()
                .starts_with("Transaction 1 of the 4 that finish"),
            "{}",
            third.prepared.note.plain()
        );
        let tx = decode_v1_transaction(&third.prepared.wire).unwrap();
        assert_eq!(tx.instructions.len(), 2);
        assert!(tx.instructions.iter().all(|ix| ix.data.len() == 1 + 2));
        assert_eq!(
            pollster::block_on(initialize_state(&rpc, &wk(scheme, &key))).unwrap(),
            InitializeState::Unfinished { left: 4 }
        );

        // Whole but for its nonce: the last, which only writes it.
        let rpc =
            FakeRpc::default().with_account(account, unfinished_mayo2(&key, scheme.account_len()));
        let last = step(&rpc).unwrap();
        assert_eq!((last.step, last.of, last.finishes), (1, 1, true));
        let tx = decode_v1_transaction(&last.prepared.wire).unwrap();
        assert_eq!(tx.instructions.len(), 1);
        let words = last.prepared.note.plain();
        assert!(words.starts_with("This finishes"), "{words}");
        assert!(
            words.contains("once it lands the wallet can sign"),
            "{words}"
        );

        // Complete: nothing to send.
        let mut complete = unfinished_mayo2(&key, scheme.account_len());
        complete.data[..32].fill(4);
        let rpc = FakeRpc::default().with_account(account, complete);
        assert_eq!(step(&rpc), None);
        assert!(pollster::block_on(initialize(&rpc, payer, &wk(scheme, &key))).is_err());

        // Another key's account at the address is not finished for it.
        let (other, _) = wallet_core::vector::new_held_key(scheme);
        let rpc = FakeRpc::default().with_account(account, unfinished_mayo2(&other, after_two));
        assert!(pollster::block_on(initialize_step(&rpc, payer, &wk(scheme, &key), None)).is_err());
    }

    /// Should the node say two `Initialize`s no longer fit in one
    /// transaction's compute, the step goes alone, and how many are left is
    /// counted again for one a transaction: what the Sign screen, the run and
    /// Submit then say. The plan still goes on from the account's length. A
    /// node that says nothing of compute changes nothing.
    #[test]
    fn a_creation_step_that_runs_out_of_compute_is_planned_one_initialize_a_transaction() {
        use wallet_core::simulate::SimulationReply;
        let scheme = SchemeId::Mayo2;
        let (key, _) = wallet_core::vector::new_held_key(scheme);
        let account = address(&PROGRAM_ID, scheme, &key).unwrap();
        let payer = pk(2);
        let out_of_compute = SimulationReply {
            err: Some(serde_json::json!({
                "InstructionError": [1, "ComputationalBudgetExceeded"]
            })),
            logs: vec!["Program FcSX… failed: exceeded CUs meter at BPF instruction".into()],
            units_consumed: Some(1_400_000),
            ..SimulationReply::default()
        };
        let simulated = |reply: Option<SimulationReply>, len: Option<usize>| {
            let mut rpc = FakeRpc::default();
            if let Some(len) = len {
                rpc = rpc.with_account(account, unfinished_mayo2(&key, len));
            }
            rpc.simulation = reply;
            // A run that sent the two before, from nothing.
            let so_far = len.map(|len| SoFar {
                landed: 2,
                from_nothing: true,
                at: len,
            });
            pollster::block_on(initialize_step(&rpc, payer, &wk(scheme, &key), so_far))
                .unwrap()
                .unwrap()
        };
        let calls = |step: &InitializeStep| {
            decode_v1_transaction(&step.prepared.wire)
                .unwrap()
                .instructions
                .len()
        };

        // From nothing: twelve calls, one a transaction.
        let first = simulated(Some(out_of_compute.clone()), None);
        assert_eq!(calls(&first), 1);
        assert_eq!((first.step, first.of), (1, 12));
        let words = first.prepared.note.plain();
        assert!(words.starts_with("Transaction 1 of the 12"), "{words}");
        assert!(words.contains("no longer fit"), "{words}");
        assert!(words.contains("11 transactions after this one"), "{words}");

        // After the run's two transactions of two: those two, and the eight
        // calls left, one a transaction.
        let after_two = 112 + 2928 + 7 * 1024 + 3 * 10 * 1024;
        let third = simulated(Some(out_of_compute.clone()), Some(after_two));
        assert_eq!(calls(&third), 1);
        assert_eq!((third.step, third.of), (3, 10));
        assert!(third
            .prepared
            .note
            .plain()
            .starts_with("Transaction 3 of the 10 that create"));

        // A simulation that lands, fails otherwise, or cannot be had: two.
        let landed = SimulationReply {
            units_consumed: Some(1_202_092),
            ..SimulationReply::default()
        };
        let other = SimulationReply {
            err: Some(serde_json::json!({ "InstructionError": [0, { "Custom": 6 }] })),
            ..SimulationReply::default()
        };
        for reply in [Some(landed), Some(other), None] {
            let third = simulated(reply, Some(after_two));
            assert_eq!(calls(&third), 2);
            assert_eq!((third.step, third.of), (3, 6));
        }
    }

    /// A run, from the account's every length on the way: each
    /// transaction it puts on screen is the one after the last it sent, of
    /// as many as it sent and has left, and the last is numbered as the
    /// last. So with one `Initialize` a transaction, two, or two and then
    /// one once the node says they no longer fit; and for a run that
    /// begins part way, which counts from there and says it finishes the
    /// account.
    #[test]
    fn a_creation_run_numbers_its_transactions_truly_at_every_length() {
        use wallet_core::simulate::SimulationReply;
        use wallet_core::vector::HEADER_LEN;
        let payer = pk(2);
        let out_of_compute = SimulationReply {
            err: Some(serde_json::json!({
                "InstructionError": [0, "ComputationalBudgetExceeded"]
            })),
            ..SimulationReply::default()
        };
        for scheme in [SchemeId::Mayo2, SchemeId::MlDsa44] {
            let (key, _) = wallet_core::vector::new_held_key(scheme);
            let account = address(&PROGRAM_ID, scheme, &key).unwrap();
            let appends = scheme.initialize_appends(None);
            let unfinished = |len: usize| {
                let mut data = vec![0u8; len];
                data[32..64].copy_from_slice(&wallet_core::vector::seed(scheme, &key));
                data[64..96].copy_from_slice(scheme.verifier().as_ref());
                crate::testing::vector_lens(&mut data, scheme);
                data[HEADER_LEN..HEADER_LEN + key.len()].copy_from_slice(&key);
                RawAccount {
                    lamports: 1,
                    data,
                    owner: PROGRAM_ID,
                    executable: false,
                    rent_epoch: 0,
                }
            };
            // The node says two no longer fit from the `alone_from`-th
            // transaction of the run on: never, at once, or after two.
            for (alone_from, begin_after) in [
                (None, 0),
                (Some(0), 0),
                (Some(2), 0),
                (Some(0), 3),
                (None, 2),
            ] {
                // An account of three calls is begun after two at most.
                let begin_after = begin_after.min(appends.len() - 1);
                let case = format!(
                    "{scheme:?}, alone from {alone_from:?}, begun after {begin_after} calls"
                );
                // The calls sent so far, and the run's count.
                let mut calls = begin_after;
                let mut so_far: Option<SoFar> = None;
                let mut sent = 0;
                loop {
                    let mut rpc = FakeRpc::default();
                    if calls > 0 {
                        let len = HEADER_LEN + key.len() + appends[..calls].iter().sum::<usize>();
                        rpc = rpc.with_account(account, unfinished(len));
                    }
                    if alone_from.is_some_and(|from| sent >= from) {
                        rpc.simulation = Some(out_of_compute.clone());
                    }
                    let step =
                        pollster::block_on(initialize_step(&rpc, payer, &wk(scheme, &key), so_far))
                            .unwrap()
                            .unwrap();
                    assert_eq!(step.step, sent + 1, "{case}");
                    assert!(step.step <= step.of, "{case}");
                    assert_eq!(step.finishes, begin_after > 0, "{case}");
                    let in_it = decode_v1_transaction(&step.prepared.wire)
                        .unwrap()
                        .instructions
                        .len();
                    calls += in_it;
                    sent += 1;
                    assert_eq!(
                        step.to_len,
                        HEADER_LEN + key.len() + appends[..calls].iter().sum::<usize>(),
                        "{case}"
                    );
                    so_far = Some(SoFar {
                        landed: sent,
                        from_nothing: begin_after == 0,
                        at: step.to_len,
                    });
                    let words = step.prepared.note.plain();
                    if calls == appends.len() {
                        // The last: numbered so, and nothing follows.
                        assert_eq!(step.step, step.of, "{case}");
                        // A creation of one transaction says only what it does.
                        if step.of > 1 || step.finishes {
                            assert!(
                                words.contains("once it lands the wallet can sign"),
                                "{case}: {words}"
                            );
                        }
                        break;
                    }
                    assert!(step.step < step.of, "{case}");
                    assert!(!words.contains("This is the last"), "{case}: {words}");
                    assert!(sent < 20, "{case}");
                }
                let expected = match (scheme, alone_from, begin_after) {
                    (SchemeId::Mayo2, None, 0) => 6,
                    (SchemeId::Mayo2, Some(0), 0) => 12,
                    (SchemeId::Mayo2, Some(2), 0) => 10,
                    (SchemeId::Mayo2, Some(0), 3) => 9,
                    (SchemeId::Mayo2, None, 2) => 5,
                    (SchemeId::MlDsa44, None, 0) => 1,
                    (SchemeId::MlDsa44, Some(0), 0) => 3,
                    (SchemeId::MlDsa44, Some(2), 0) => 1,
                    (SchemeId::MlDsa44, _, 2) => 1,
                    _ => unreachable!(),
                };
                assert_eq!(sent, expected, "{case}");
            }
        }
    }

    /// A run from nothing whose third transaction someone else lands (the
    /// same step on another device, or signed twice): it counts its own
    /// two and the three left, and says from then on that they finish the
    /// account, not that five created it.
    #[test]
    fn a_run_the_chain_went_past_says_it_finishes_the_account() {
        use wallet_core::vector::HEADER_LEN;
        let (payer, scheme) = (pk(2), SchemeId::Mayo2);
        let (key, _) = wallet_core::vector::new_held_key(scheme);
        let account = address(&PROGRAM_ID, scheme, &key).unwrap();
        let appends = scheme.initialize_appends(None);
        let at = |calls: usize| HEADER_LEN + key.len() + appends[..calls].iter().sum::<usize>();
        let step = |calls: usize, so_far: Option<SoFar>| {
            let mut rpc = FakeRpc::default();
            if calls > 0 {
                rpc = rpc.with_account(account, unfinished_mayo2(&key, at(calls)));
            }
            pollster::block_on(initialize_step(&rpc, payer, &wk(scheme, &key), so_far))
                .unwrap()
                .unwrap()
        };
        let so_far = |landed: usize, step: &InitializeStep| {
            Some(SoFar {
                landed,
                from_nothing: !step.finishes,
                at: step.to_len,
            })
        };
        let first = step(0, None);
        assert_eq!((first.step, first.of, first.finishes), (1, 6, false));
        let second = step(2, so_far(1, &first));
        assert_eq!((second.step, second.of, second.finishes), (2, 6, false));
        // Its second landed at 4 calls; another transaction took it to 6.
        let third = step(6, so_far(2, &second));
        assert_eq!((third.step, third.of, third.finishes), (3, 5, true));
        let words = third.prepared.note.plain();
        assert!(
            words.starts_with("Transaction 3 of the 5 that finish"),
            "{words}"
        );
        let mut last = third;
        for (landed, calls) in [(3, 8), (4, 10)] {
            last = step(calls, so_far(landed, &last));
            assert_eq!((last.step, last.of, last.finishes), (landed + 1, 5, true));
        }
        let words = last.prepared.note.plain();
        assert!(
            words.starts_with("Transaction 5 of the 5 that finish"),
            "{words}"
        );
        assert!(
            words.contains("once it lands the wallet can sign"),
            "{words}"
        );
    }

    #[test]
    fn creating_an_account_costs_its_rent_alone() {
        let rpc = FakeRpc::default();
        for scheme in SchemeId::ALL {
            let cost = pollster::block_on(initialize_cost(&rpc, scheme)).unwrap();
            let transactions = if scheme == SchemeId::Mayo2 { 6 } else { 1 };
            assert_eq!(
                cost,
                InitializeCost {
                    rent: 2_282_880,
                    transactions
                },
                "{scheme:?}"
            );
        }
    }

    #[test]
    fn an_account_is_created_finished_or_refused_as_the_chain_has_it() {
        let key = KeypairSigner::new_random().pubkey().to_bytes().to_vec();
        let account = address(&PROGRAM_ID, SchemeId::Ed25519, &key).unwrap();
        let state = |raw: Option<RawAccount>| {
            let rpc = match raw {
                Some(raw) => FakeRpc::default().with_account(account, raw),
                None => FakeRpc::default(),
            };
            pollster::block_on(initialize_state(&rpc, &wk(SchemeId::Ed25519, &key))).unwrap()
        };
        assert_eq!(state(None), InitializeState::Absent);
        assert_eq!(
            state(Some(ed25519_account(&key, 3, 900))),
            InitializeState::Created
        );
        // Its first `Initialize` landed and its nonce is not written yet.
        let mut unfinished = ed25519_account(&key, 3, 900);
        unfinished.data[..32].fill(0);
        assert_eq!(
            state(Some(unfinished.clone())),
            InitializeState::Unfinished { left: 1 }
        );
        // SOL sent to the address before the account exists: the System
        // program's, with no data. The program creates the account all the
        // same, funding only what the rent lacks.
        let funded = RawAccount {
            lamports: 5_000_000,
            data: Vec::new(),
            owner: wallet_core::SYSTEM_PROGRAM_ID,
            executable: false,
            rent_epoch: 0,
        };
        assert_eq!(state(Some(funded.clone())), InitializeState::Absent);
        // Another key's, another program's, or the System program's with
        // data.
        let other = ed25519_account(&[9; 32], 3, 900);
        let mut owner = ed25519_account(&key, 3, 900);
        owner.owner = pk(5);
        let mut with_data = funded;
        with_data.data = vec![1; 8];
        for raw in [other, owner, with_data] {
            assert!(matches!(state(Some(raw)), InitializeState::Unusable(_)));
        }
        // Moved by `Migrate`, finished or not: to another verifier, or to
        // another Ed25519 key, which an Ed25519 account takes only so.
        // Finishing it would finish that move.
        let mut verifier = unfinished.clone();
        verifier.data[64..96].copy_from_slice(SchemeId::Xmss.verifier().as_ref());
        let mut moving = unfinished;
        moving.data[112..144].copy_from_slice(&[9; 32]);
        let mut moved_key = ed25519_account(&key, 3, 900);
        moved_key.data[112..144].copy_from_slice(&[9; 32]);
        for (raw, words) in [
            (verifier, "now uses another scheme, XMSS"),
            (moving, "moved to another Ed25519 key"),
            (moved_key, "moved to another Ed25519 key"),
        ] {
            assert!(
                matches!(state(Some(raw)), InitializeState::Unusable(ref why) if why.contains(words)),
                "{words}"
            );
        }
    }

    #[test]
    fn an_account_moved_to_another_scheme_is_neither_rotated_nor_closed() {
        let closing = closing();
        let mut moved = ed25519_account(&closing.key, 3, 900);
        moved.data[64..96].copy_from_slice(SchemeId::Xmss.verifier().as_ref());
        moved.data.resize(SchemeId::Xmss.account_len(), 0);
        let rpc = node(&closing, None).with_account(closing.account, moved);
        let ready = pollster::block_on(close_ready(
            &rpc,
            &closing.route,
            &wk(SchemeId::Ed25519, &closing.key),
        ))
        .unwrap();
        assert_eq!(
            ready.state,
            CloseAccount::Migrated {
                was: SchemeId::Ed25519,
                now: Some(SchemeId::Xmss)
            }
        );
        assert!(ready.refusal().unwrap().contains("moved to an XMSS key"));
        assert!(matches!(
            pollster::block_on(initialize_state(&rpc, &wk(SchemeId::Ed25519, &closing.key))).unwrap(),
            InitializeState::Unusable(why) if why.contains("now uses another scheme")
        ));
    }

    /// An Ed25519 account moved to another Ed25519 key holds a key this
    /// wallet does not: no close is built, which could not land, and the
    /// wallet is told so.
    #[test]
    fn an_account_moved_to_another_key_of_its_scheme_is_not_closed() {
        let closing = closing();
        let mut moved = ed25519_account(&closing.key, 3, 900);
        moved.data[112..144].copy_from_slice(&[9; 32]);
        let rpc = node(&closing, None).with_account(closing.account, moved);
        let ready = pollster::block_on(close_ready(
            &rpc,
            &closing.route,
            &wk(SchemeId::Ed25519, &closing.key),
        ))
        .unwrap();
        assert_eq!(
            ready.state,
            CloseAccount::Migrated {
                was: SchemeId::Ed25519,
                now: Some(SchemeId::Ed25519)
            }
        );
        assert!(ready
            .refusal()
            .unwrap()
            .contains("moved to another Ed25519 key"));
        let keys = CloseKeys {
            key: closing.key.clone(),
            origin: None,
            own_floor: None,
        };
        let refused = pollster::block_on(close(&rpc, &closing.route, &keys, pk(4))).unwrap_err();
        assert!(
            refused
                .to_string()
                .contains("was moved to another Ed25519 key"),
            "{refused}"
        );
        assert!(matches!(
            pollster::block_on(initialize_state(&rpc, &wk(SchemeId::Ed25519, &closing.key))).unwrap(),
            InitializeState::Unusable(why) if why.contains("moved to another Ed25519 key")
        ));
    }

    /// A transfer out of the wallet of the Ed25519 `key`, wrapped for its
    /// account at nonce `[4; 32]`, as `ed25519_account` holds it.
    fn wrapped_for(key: &[u8]) -> DecodedTx {
        wrapped_as(SchemeId::Ed25519, key)
    }

    /// [`wrapped_for`], for the wallet of `key` under `scheme`.
    fn wrapped_as(scheme: SchemeId, key: &[u8]) -> DecodedTx {
        let account = address(&PROGRAM_ID, scheme, key).unwrap();
        let site = crate::testing::transfer(system_pda(&account), pk(5));
        let wire = wallet_core::relay::wrap_for_vector(
            &site,
            &[wallet_core::relay::VectorWrap {
                account,
                scheme,
                nonce: [4; 32],
                update: None,
            }],
            pk(2),
            solana_hash::Hash::default(),
            100,
        )
        .unwrap();
        decode_v1_transaction(&wire).unwrap()
    }

    /// What the chain takes no signature for is read so from the account
    /// alone, with no key from the build: what a device that sends has after
    /// scanning back a transaction an offline device signed. Moved to
    /// another key of the scheme (the key held does not give the seed), to
    /// a verifier this build does not know, or still being created; the
    /// wallet's own account, finished, is not refused.
    #[test]
    fn what_the_chain_takes_no_signature_for_is_read_from_the_account_alone() {
        let key = KeypairSigner::new_random().pubkey().to_bytes().to_vec();
        let account = address(&PROGRAM_ID, SchemeId::Ed25519, &key).unwrap();
        let tx = wrapped_for(&key);
        let read = |raw: RawAccount, before: &[VectorContext]| {
            let rpc = FakeRpc::default().with_account(account, raw);
            let now = pollster::block_on(read_context(&rpc, &tx, before)).unwrap();
            let refused = pollster::block_on(refuse_moved_signers(&rpc, &tx, before));
            (now, refused)
        };
        let note = [VectorContext {
            account,
            scheme: SchemeId::Ed25519,
            nonce: Some([4; 32]),
            key: None,
            leaf_floor: 0,
            cannot_sign: None,
        }];

        let (now, refused) = read(ed25519_account(&key, 3, 900), &[]);
        assert_eq!(now[0].cannot_sign, None);
        assert_eq!(now[0].nonce, Some([4; 32]));
        assert_eq!(refused, Ok(()));

        let mut moved = ed25519_account(&key, 3, 900);
        moved.data[112..144].copy_from_slice(&[9; 32]);
        for before in [&[][..], &note[..]] {
            let (now, refused) = read(moved.clone(), before);
            assert_eq!(
                now[0].cannot_sign,
                Some(CannotSign::Moved {
                    now: Some(SchemeId::Ed25519)
                })
            );
            // Finished: its nonce is the chain's, for the other signers.
            assert_eq!(now[0].nonce, Some([4; 32]));
            assert!(
                refused
                    .as_ref()
                    .is_err_and(|why| why.contains("moved to another Ed25519 key")),
                "{refused:?}"
            );
        }

        let mut unknown = ed25519_account(&key, 3, 900);
        unknown.data[64..96].copy_from_slice(pk(8).as_ref());
        for before in [&[][..], &note[..]] {
            let (now, refused) = read(unknown.clone(), before);
            assert_eq!(now[0].cannot_sign, Some(CannotSign::Moved { now: None }));
            assert_eq!(now[0].scheme, SchemeId::Ed25519);
            assert!(
                refused
                    .as_ref()
                    .is_err_and(|why| why.contains("one this build does not know")),
                "{refused:?}"
            );
        }

        let mut creating = ed25519_account(&key, 3, 900);
        creating.data[..32].copy_from_slice(&[0; 32]);
        let (now, refused) = read(creating, &note);
        assert_eq!(now[0].cannot_sign, Some(CannotSign::Unfinished));
        assert!(
            refused
                .as_ref()
                .is_err_and(|why| why.contains("still being created")),
            "{refused:?}"
        );
    }

    /// The same of a MAYO-2 account, read by its head alone (header and
    /// key, [`HEAD_LEN`]) though the account is 122,752 bytes: its own
    /// creation reads as still being created after each of the six
    /// transactions that may have landed, never as moved; another MAYO-2
    /// key written over it, finished or part way, reads as moved.
    #[test]
    fn a_mayo2_account_part_way_through_its_own_creation_is_unfinished_not_moved() {
        use wallet_core::vector::{seed, HEADER_LEN};
        let mayo2 = SchemeId::Mayo2;
        let key: Vec<u8> = (0..mayo2.key_len()).map(|at| (at % 251) as u8).collect();
        let other: Vec<u8> = key.iter().map(|byte| byte ^ 0x5a).collect();
        let account = address(&PROGRAM_ID, mayo2, &key).unwrap();
        let tx = wrapped_as(mayo2, &key);
        // The account `key`'s creation leaves `len` bytes long, holding
        // `written` as its key, with `nonce` (zeros: not finished).
        let raw = |len: usize, written: &[u8], nonce: [u8; 32]| {
            let mut data = vec![0u8; len];
            data[..32].copy_from_slice(&nonce);
            data[32..64].copy_from_slice(&seed(mayo2, &key));
            data[64..96].copy_from_slice(mayo2.verifier().as_ref());
            crate::testing::vector_lens(&mut data, mayo2);
            data[96..104].copy_from_slice(&3u64.to_le_bytes());
            data[HEADER_LEN..HEADER_LEN + written.len()].copy_from_slice(written);
            RawAccount {
                lamports: 1,
                data,
                owner: PROGRAM_ID,
                executable: false,
                rent_epoch: 0,
            }
        };
        let read = |raw: RawAccount, before: &[VectorContext]| {
            let rpc = FakeRpc::default().with_account(account, raw);
            let now = pollster::block_on(read_context(&rpc, &tx, before)).unwrap();
            let refused = pollster::block_on(refuse_moved_signers(&rpc, &tx, before));
            (now, refused)
        };
        let built = [VectorContext {
            account,
            scheme: mayo2,
            nonce: Some([4; 32]),
            key: Some(key.clone()),
            leaf_floor: 0,
            cannot_sign: None,
        }];
        assert_eq!(HEAD_LEN, HEADER_LEN + mayo2.key_len());

        // After each transaction but the last, as the plan packs its calls.
        let plan = mayo2.initialize_transactions(None);
        let appends = mayo2.initialize_appends(None);
        assert_eq!(plan.len(), 6);
        let mut calls = 0;
        for (landed, in_it) in plan.iter().enumerate().take(plan.len() - 1) {
            calls += in_it;
            // The first call writes the key, and each appends to it.
            let len = HEADER_LEN + key.len() + appends[..calls].iter().sum::<usize>();
            assert_eq!(transactions_left(mayo2, Some(len)), 5 - landed);
            for before in [&[][..], &built[..]] {
                let (now, refused) = read(raw(len, &key, [0; 32]), before);
                assert_eq!(
                    now[0].cannot_sign,
                    Some(CannotSign::Unfinished),
                    "after {} of 6",
                    landed + 1
                );
                assert_eq!(now[0].scheme, mayo2);
                assert_eq!(now[0].nonce, None);
                assert!(
                    refused
                        .as_ref()
                        .is_err_and(|why| why.contains("still being created")),
                    "{refused:?}"
                );
            }
        }
        // Finished, its own.
        let whole = mayo2.account_len();
        let (now, refused) = read(raw(whole, &key, [4; 32]), &built);
        assert_eq!(now[0].cannot_sign, None);
        assert_eq!(now[0].nonce, Some([4; 32]));
        assert_eq!(now[0].key.as_deref(), Some(&key[..]));
        assert_eq!(refused, Ok(()));

        // Moved to another MAYO-2 key, part way and finished.
        for (len, nonce) in [(HEAD_LEN + 4_096, [0; 32]), (whole, [4; 32])] {
            for before in [&[][..], &built[..]] {
                let (now, refused) = read(raw(len, &other, nonce), before);
                assert_eq!(
                    now[0].cannot_sign,
                    Some(CannotSign::Moved { now: Some(mayo2) }),
                    "{len}"
                );
                assert!(
                    refused
                        .as_ref()
                        .is_err_and(|why| why.contains("moved to another MAYO-2 key")),
                    "{refused:?}"
                );
            }
        }
    }

    #[test]
    fn a_missing_account_reads_as_none() {
        let found = pollster::block_on(read_account(&FakeRpc::default(), &pk(9))).unwrap();
        assert!(found.is_none());
    }

    /// A Vector wallet of an Ed25519 key, paid for by a hot wallet, and the
    /// route to it.
    struct Closing {
        key: Vec<u8>,
        account: Pubkey,
        route: SigningRoute,
        payer: Pubkey,
    }

    fn closing() -> Closing {
        let fees = WalletRecord::from_keypair_seed("Fees", [7; 32]);
        let payer = fees.address().unwrap();
        let key = KeypairSigner::new_random().pubkey().to_bytes().to_vec();
        let mut wallet = WalletRecord::vector(
            "Vector",
            SchemeId::Ed25519,
            PROGRAM_ID,
            key.clone(),
            wallet_core::Authority::Outside,
        );
        wallet.kind.set_fee_payer(Some(fees.id));
        let id = wallet.id;
        let route = wallet_core::signing_route(&[fees, wallet], id).unwrap();
        let account = address(&PROGRAM_ID, SchemeId::Ed25519, &key).unwrap();
        assert_eq!(route.address, system_pda(&account));
        Closing {
            key,
            account,
            route,
            payer,
        }
    }

    /// The Ed25519 account of `key`, created in slot `created`, holding
    /// `rent`.
    fn ed25519_account(key: &[u8], created: u64, rent: u64) -> RawAccount {
        use wallet_core::vector::{seed, HEADER_LEN};
        let mut data = vec![0u8; SchemeId::Ed25519.account_len()];
        data[..32].copy_from_slice(&[4; 32]);
        data[32..64].copy_from_slice(&seed(SchemeId::Ed25519, key));
        data[64..96].copy_from_slice(SchemeId::Ed25519.verifier().as_ref());
        crate::testing::vector_lens(&mut data, SchemeId::Ed25519);
        data[96..104].copy_from_slice(&created.to_le_bytes());
        data[104] = 254;
        data[105] = 253;
        data[HEADER_LEN..].copy_from_slice(key);
        RawAccount {
            lamports: rent,
            data,
            owner: PROGRAM_ID,
            executable: false,
            rent_epoch: 0,
        }
    }

    fn clock(slot: u64) -> RawAccount {
        let mut data = vec![0u8; 40];
        data[..8].copy_from_slice(&slot.to_le_bytes());
        RawAccount {
            lamports: 1,
            data,
            owner: SYSVAR_OWNER,
            executable: false,
            rent_epoch: 0,
        }
    }

    /// A node at slot 10 that has the stake history, and the account when
    /// it was created in `created`.
    fn node(closing: &Closing, created: Option<u64>) -> FakeRpc {
        let rpc = FakeRpc::default()
            .with_account(CLOCK_SYSVAR, clock(10))
            .with_account(STAKE_HISTORY_ID, stake_history_account());
        match created {
            Some(slot) => {
                rpc.with_account(closing.account, ed25519_account(&closing.key, slot, 900))
            }
            None => rpc,
        }
    }

    fn keys(closing: &Closing) -> CloseKeys {
        CloseKeys {
            key: closing.key.clone(),
            ..CloseKeys::default()
        }
    }

    #[test]
    fn an_emptied_wallet_is_ready_and_its_close_signs_as_the_account_for_the_payer() {
        let closing = closing();
        let rpc = node(&closing, Some(3));
        let ready = pollster::block_on(close_ready(
            &rpc,
            &closing.route,
            &wk(SchemeId::Ed25519, &closing.key),
        ))
        .unwrap();
        assert_eq!(ready.state, CloseAccount::Open { rent: 900 });
        assert!(ready.is_empty());
        assert_eq!(ready.refusal(), None);

        let receiver = pk(9);
        let made =
            pollster::block_on(close(&rpc, &closing.route, &keys(&closing), receiver)).unwrap();
        let tx = decode_v1_transaction(&made.wire).unwrap();
        assert_eq!(tx.fee_payer(), Some(closing.payer));
        assert_eq!(tx.signers.len(), 1);
        assert_eq!(tx.native_instructions().len(), 3);
        assert!(tx.accounts.iter().any(|meta| meta.pubkey == receiver));
        assert!(made
            .note
            .0
            .contains(&wallet_core::Part::Address(closing.account)));
        assert!(made.note.0.contains(&wallet_core::Part::Address(receiver)));
    }

    #[test]
    fn whatever_the_address_still_holds_is_named_and_the_close_refused() {
        let closing = closing();
        let owner = closing.route.address;
        let mint = pk(30);
        let token = pk(31);
        let stake = pk(32);
        let nonce = pk(33);
        let rpc = node(&closing, Some(3))
            .with_balance(owner, 5_000)
            .with_account(
                owner,
                RawAccount {
                    lamports: 5_000,
                    data: Vec::new(),
                    owner: wallet_core::SYSTEM_PROGRAM_ID,
                    executable: false,
                    rent_epoch: 0,
                },
            )
            .with_tokens(
                owner,
                vec![wallet_core::DiscoveredTokenAccount {
                    pubkey: token,
                    owner,
                    mint,
                    amount: 0,
                    decimals: 0,
                }],
            )
            .with_account(
                token,
                token_account(wallet_core::TOKEN_PROGRAM_ID, mint, owner, 0),
            )
            .with_account(mint, mint_account(wallet_core::TOKEN_PROGRAM_ID, 0))
            .with_program_accounts(
                owner,
                StakeRole::Staker.offset(),
                vec![(stake, stake_account(owner, pk(40), 2))],
            )
            .with_program_accounts(owner, 8, vec![(nonce, nonce_account(owner).0)]);
        let ready = pollster::block_on(close_ready(
            &rpc,
            &closing.route,
            &wk(SchemeId::Ed25519, &closing.key),
        ))
        .unwrap();
        assert_eq!(ready.state, CloseAccount::Open { rent: 900 });
        assert_eq!(ready.lamports, 5_000);
        assert_eq!(ready.tokens.len(), 1);
        assert_eq!(ready.stakes.len(), 1);
        assert_eq!(ready.nonces.len(), 1);
        assert!(!ready.is_empty());
        let words = ready.refusal().unwrap();
        assert!(
            words.contains(
                "still holds 0.000005 SOL, 1 token account, 1 stake account and 1 nonce account"
            ),
            "{words}"
        );

        let refused = pollster::block_on(close(&rpc, &closing.route, &keys(&closing), pk(9)));
        assert_eq!(refused, Err(FlowError::Refused(words)));
    }

    #[test]
    fn an_account_not_there_or_made_in_this_slot_is_not_ready() {
        let closing = closing();
        let missing = pollster::block_on(close_ready(
            &node(&closing, None),
            &closing.route,
            &wk(SchemeId::Ed25519, &closing.key),
        ))
        .unwrap();
        assert_eq!(missing.state, CloseAccount::Missing);
        assert!(missing.refusal().unwrap().contains("not on this cluster"));

        let fresh = node(&closing, Some(10));
        let ready = pollster::block_on(close_ready(
            &fresh,
            &closing.route,
            &wk(SchemeId::Ed25519, &closing.key),
        ))
        .unwrap();
        assert_eq!(ready.state, CloseAccount::CreatedNow { slot: 10 });
        // Nothing is left at the address, and still it waits for the slot.
        assert!(ready.is_empty());
        assert!(ready.refusal().unwrap().contains("a later one"));
        let refused = pollster::block_on(close(&fresh, &closing.route, &keys(&closing), pk(9)));
        assert!(matches!(refused, Err(FlowError::Refused(words)) if words.contains("a later one")));
    }

    #[test]
    fn an_account_that_is_not_a_complete_vector_account_is_unfinished() {
        let closing = closing();
        let mut raw = ed25519_account(&closing.key, 3, 900);
        raw.data[..32].fill(0);
        let rpc = node(&closing, None).with_account(closing.account, raw);
        let ready = pollster::block_on(close_ready(
            &rpc,
            &closing.route,
            &wk(SchemeId::Ed25519, &closing.key),
        ))
        .unwrap();
        assert_eq!(ready.state, CloseAccount::Unfinished);
        assert!(ready.refusal().is_some());
    }

    #[test]
    fn stake_accounts_that_cannot_be_listed_refuse_but_nonce_accounts_do_not() {
        let closing = closing();
        let rpc = node(&closing, Some(3)).failing_program_accounts(closing.route.address);
        let ready = pollster::block_on(close_ready(
            &rpc,
            &closing.route,
            &wk(SchemeId::Ed25519, &closing.key),
        ))
        .unwrap();
        assert!(ready.stakes_unread.is_some());
        assert!(ready.nonces_unread.is_some());
        assert!(!ready.is_empty());
        let words = ready.refusal().unwrap();
        assert!(
            words.contains("could not list the stake accounts"),
            "{words}"
        );
        assert!(!words.contains("nonce"), "{words}");
    }

    #[test]
    fn the_rent_cannot_go_to_the_wallet_or_its_account() {
        let closing = closing();
        let rpc = node(&closing, Some(3));
        for receiver in [closing.route.address, closing.account] {
            let refused =
                pollster::block_on(close(&rpc, &closing.route, &keys(&closing), receiver));
            assert!(
                matches!(&refused, Err(FlowError::Refused(words)) if words.contains("Choose another address")),
                "{refused:?}"
            );
        }
    }

    #[test]
    fn a_node_that_does_not_say_its_slot_builds_nothing() {
        let closing = closing();
        let rpc =
            FakeRpc::default().with_account(closing.account, ed25519_account(&closing.key, 3, 900));
        let refused = pollster::block_on(close_ready(
            &rpc,
            &closing.route,
            &wk(SchemeId::Ed25519, &closing.key),
        ));
        assert!(matches!(refused, Err(FlowError::Refused(words)) if words.contains("slot")));
    }

    #[test]
    fn a_wallet_that_is_not_a_vector_wallet_is_refused() {
        let fees = WalletRecord::from_keypair_seed("Fees", [7; 32]);
        let id = fees.id;
        let route = wallet_core::signing_route(&[fees], id).unwrap();
        let refused = pollster::block_on(close_ready(
            &FakeRpc::default(),
            &route,
            &wk(SchemeId::Ed25519, &[1; 32]),
        ));
        assert!(
            matches!(refused, Err(FlowError::Refused(words)) if words.contains("not a Vector wallet"))
        );
    }
}

/// Which signature moved an account, read from its history, and what an
/// answer to the XMSS question does.
#[cfg(test)]
mod move_tests {
    use super::*;
    use crate::testing::{pk, FakeRpc};
    use solana_hash::Hash;
    use wallet_core::idl::sha256_bytes;
    use wallet_core::vector::address;
    use wallet_core::vector::{new_xmss_authority, XmssUse};
    use wallet_core::{AddressSignature, LandedTx};

    fn landed(wire: Vec<u8>, err: Option<&str>) -> LandedTx {
        LandedTx {
            slot: 1,
            block_time: None,
            wire,
            err: err.map(str::to_string),
            fee: 5_000,
            loaded_writable: Vec::new(),
            loaded_readonly: Vec::new(),
            pre_balances: Vec::new(),
            post_balances: Vec::new(),
            token_balances: Vec::new(),
            logs: Vec::new(),
        }
    }

    fn listed(signature: TxId, err: Option<&str>) -> AddressSignature {
        AddressSignature {
            signature,
            slot: 1,
            block_time: None,
            err: err.map(str::to_string),
        }
    }

    /// An XMSS account made with `created`, moved to `next` by a rotation
    /// whose signature is `signature`: the rotation's wire, and the state
    /// it leaves.
    fn moved(created: &[u8], next: &[u8], signature: &[u8]) -> (Vec<u8>, AccountState) {
        let account = address(&PROGRAM_ID, SchemeId::Xmss, created).unwrap();
        let update = xmss_update(1);
        let message = rotation_message(account, &update, next, &[1; 32]).unwrap();
        let instructions = build_rotation(account, &update, next, &message, signature).unwrap();
        let wire = wallet_core::compile_v1_budget(
            pk(1),
            instructions,
            None,
            Some(Hash::new_from_array([4; 32])),
            ComputeBudgetSpec::default(),
        )
        .unwrap()
        .wire;
        let state = AccountState {
            account: account.to_bytes(),
            verifier: SchemeId::Xmss.verifier().to_bytes(),
            nonce: message,
            leaf_floor: 0,
            key: next.to_vec(),
        };
        (wire, state)
    }

    #[test]
    fn the_move_is_found_among_the_account_s_latest_transactions() {
        let (created, _) = new_xmss_authority();
        let (next, _) = new_xmss_authority();
        let signature = vec![7u8; SchemeId::Xmss.signature_len()];
        let (wire, state) = moved(&created, &next, &signature);
        let account = Pubkey::new_from_array(state.account);
        let (the_move, after, failed) = (
            TxId::Signature(solana_signature::Signature::from([1; 64])),
            TxId::Signature(solana_signature::Signature::from([2; 64])),
            TxId::Signature(solana_signature::Signature::from([3; 64])),
        );
        let mut rpc = FakeRpc::default();
        // Newest first: a transfer to the account, a failed one, the move.
        rpc.history.insert(
            account,
            vec![
                listed(after, None),
                listed(failed, Some("failed")),
                listed(the_move, None),
            ],
        );
        // Newer than the move: another account's rotation, which names
        // another key.
        let (other_created, _) = new_xmss_authority();
        let (elsewhere, _) = moved(&other_created, &created, &signature);
        rpc.landed.insert(after, landed(elsewhere, None));
        rpc.landed
            .insert(failed, landed(wire.clone(), Some("failed")));
        rpc.landed.insert(the_move, landed(wire.clone(), None));

        let proof = pollster::block_on(read_move_proof(&rpc, &state, &[]))
            .unwrap()
            .unwrap();
        assert_eq!(proof.account, state.account);
        assert_eq!(proof.nonce, state.nonce);
        assert_eq!(proof.signature_sha256, sha256_bytes(&signature));
        // The failed one was never read.
        assert_eq!(*rpc.landed_asked.lock().unwrap(), vec![after, the_move]);

        // A key the move did not name: nothing found.
        let other = AccountState {
            key: created.clone(),
            ..state.clone()
        };
        assert_eq!(
            pollster::block_on(read_move_proof(&rpc, &other, &[])).unwrap(),
            None
        );
        // A key that signed since: nothing looked for.
        let signed = AccountState {
            leaf_floor: 1,
            ..state.clone()
        };
        let asked = rpc.landed_asked.lock().unwrap().len();
        assert_eq!(
            pollster::block_on(read_move_proof(&rpc, &signed, &[])).unwrap(),
            None
        );
        assert_eq!(rpc.landed_asked.lock().unwrap().len(), asked);
        assert!(!wants_move_proof(&signed, &created));
        assert!(!wants_move_proof(&other, &created));
        assert!(wants_move_proof(&state, &created));
    }

    /// A signature for the `n`th transaction of a flood.
    fn flood_signature(n: usize) -> TxId {
        let mut bytes = [0u8; 64];
        bytes[..8].copy_from_slice(&(n as u64).to_le_bytes());
        bytes[63] = 0xf1;
        TxId::Signature(solana_signature::Signature::from(bytes))
    }

    #[test]
    fn a_flood_of_transactions_after_the_move_hides_it_only_from_a_device_that_did_not_send_it() {
        let (created, _) = new_xmss_authority();
        let (next, _) = new_xmss_authority();
        let signature = vec![7u8; SchemeId::Xmss.signature_len()];
        let (wire, state) = moved(&created, &next, &signature);
        let account = Pubkey::new_from_array(state.account);
        let the_move = TxId::Signature(solana_signature::Signature::from([1; 64]));
        // Anyone's transactions naming the account after the move: those
        // that succeeded, then a run of failed ones, newest first.
        let (other_created, _) = new_xmss_authority();
        let (noise, _) = moved(&other_created, &created, &signature);
        let flood = |succeeded: usize, failed: usize| {
            let mut rpc = FakeRpc::default();
            let mut history = Vec::new();
            for n in 0..succeeded {
                history.push(listed(flood_signature(n), None));
                rpc.landed
                    .insert(flood_signature(n), landed(noise.clone(), None));
            }
            for n in succeeded..succeeded + failed {
                history.push(listed(flood_signature(n), Some("failed")));
            }
            history.push(listed(the_move, None));
            rpc.history.insert(account, history);
            rpc.landed.insert(the_move, landed(wire.clone(), None));
            rpc
        };
        let read = |rpc: &FakeRpc, sent_here: &[TxId]| {
            pollster::block_on(read_move_proof(rpc, &state, sent_here)).unwrap()
        };

        // Failed transactions cost nothing to read past, over pages.
        let rpc = flood(MOVE_SEARCH - 1, 3 * MOVE_PAGE);
        assert!(read(&rpc, &[]).is_some());
        assert_eq!(rpc.landed_asked.lock().unwrap().len(), MOVE_SEARCH);

        // More that succeeded than are read: the scan gives up, having read
        // no more than its bound.
        let rpc = flood(MOVE_SEARCH, 0);
        assert_eq!(read(&rpc, &[]), None);
        assert_eq!(rpc.landed_asked.lock().unwrap().len(), MOVE_SEARCH);
        let rpc = flood(0, MOVE_LISTED + MOVE_PAGE);
        assert_eq!(read(&rpc, &[]), None);
        assert!(rpc.landed_asked.lock().unwrap().is_empty());

        // The device that sent the move reads it by its signature first,
        // however many came after it: one read, and no listing.
        let rpc = flood(3 * MOVE_SEARCH, MOVE_LISTED);
        let proof = read(&rpc, &[the_move]).unwrap();
        assert_eq!(proof.signature_sha256, sha256_bytes(&signature));
        assert_eq!(*rpc.landed_asked.lock().unwrap(), vec![the_move]);

        // A transaction sent here that did not move it, or failed, is passed
        // over, and the scan goes on to the move behind them: read once each,
        // the one sent here not read again.
        let failed_copy = flood_signature(99);
        let mut rpc = flood(2, 0);
        rpc.landed
            .insert(failed_copy, landed(wire.clone(), Some("failed")));
        let proof = read(&rpc, &[failed_copy, flood_signature(0)]).unwrap();
        assert_eq!(proof.signature_sha256, sha256_bytes(&signature));
        assert_eq!(
            *rpc.landed_asked.lock().unwrap(),
            vec![
                failed_copy,
                flood_signature(0),
                flood_signature(1),
                the_move
            ]
        );
        // With the move gone from the history too, nothing is found.
        let mut rpc = flood(2, 0);
        rpc.landed
            .insert(the_move, landed(wire.clone(), Some("failed")));
        rpc.history.get_mut(&account).unwrap().pop();
        assert_eq!(read(&rpc, &[the_move, flood_signature(0)]), None);
        assert_eq!(
            *rpc.landed_asked.lock().unwrap(),
            vec![the_move, flood_signature(0), flood_signature(1)]
        );
    }

    #[test]
    fn a_node_that_cannot_list_the_history_is_an_error_not_a_missing_proof() {
        let (created, _) = new_xmss_authority();
        let (next, _) = new_xmss_authority();
        let (_, state) = moved(&created, &next, &vec![7u8; SchemeId::Xmss.signature_len()]);
        let rpc = FakeRpc {
            offline: true,
            ..FakeRpc::default()
        };
        assert!(pollster::block_on(read_move_proof(&rpc, &state, &[])).is_err());
    }

    #[test]
    fn only_a_no_makes_an_xmss_wallet_fresh_and_only_with_the_chain_read_again() {
        let ask = XmssArrival::Ask(XmssSeen::NoAccount);
        let unread = XmssArrival::Ask(XmssSeen::Unread);
        let used = XmssArrival::Restored(XmssUse::SetUpElsewhere);
        // Not asked: restored when the chain said so, refused when it asks.
        assert_eq!(xmss_answered(used, None, None, true), Ok((true, None)));
        assert!(xmss_answered(ask, None, None, true).is_err());
        // Yes: restored, whatever the chain says now.
        for again in [ask, unread, used] {
            assert_eq!(
                xmss_answered(ask, Some(true), Some(again), true),
                Ok((true, None))
            );
        }
        // No: fresh, when the chain read again still shows no use.
        assert_eq!(
            xmss_answered(ask, Some(false), Some(ask), true),
            Ok((false, None))
        );
        // No, and the chain moved while they read: restored, and told.
        let (restored, note) = xmss_answered(ask, Some(false), Some(used), true).unwrap();
        assert!(restored);
        assert!(note.unwrap().contains("changed while you answered"));
        // No, with a node that did not answer the second read: refused.
        let refused = xmss_answered(ask, Some(false), Some(unread), true).unwrap_err();
        assert!(refused.contains("Nothing was added"), "{refused}");
        // No, on a device with no node at all: only the person can tell.
        assert_eq!(
            xmss_answered(unread, Some(false), Some(unread), false),
            Ok((false, None))
        );
    }
}

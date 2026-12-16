//! Test doubles: a node made of answers written out in a test.

use async_trait::async_trait;
use solana_hash::Hash;
use solana_nonce::state::{Data, DurableNonce, State};
use solana_nonce::versions::Versions;
use solana_pubkey::Pubkey;
use solana_stake_interface::stake_history::StakeHistory;
use solana_stake_interface::state::{Authorized, Lockup, Meta, StakeStateV2};
use std::collections::HashMap;
use std::future::poll_fn;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::task::{Poll, Waker};
use wallet_core::simulate::{SimulationReply, SimulationRequest};
use wallet_core::squads::{SquadState, SquadsProgram};
use wallet_core::stake::{EpochInfo, StakeReward};
use wallet_core::{
    compile_v1, decode_v1_transaction, AddressSignature, DecodedTx, DiscoveredTokenAccount,
    LandedTx, RawAccount, RpcError, SignatureStatus, SolanaRpc, TxId, STAKE_PROGRAM_ID,
    SYSTEM_PROGRAM_ID,
};

pub fn pk(byte: u8) -> Pubkey {
    Pubkey::new_from_array([byte; 32])
}

/// A multisig account as `program` lays it out, holding `state`, owned by
/// the program: what a node answers for a multisig's address.
pub fn multisig_account(program: SquadsProgram, state: &SquadState) -> RawAccount {
    let key = |key: Option<Pubkey>| key.unwrap_or_default().to_bytes();
    let mut data = Vec::new();
    let numbers = |data: &mut Vec<u8>| {
        data.extend_from_slice(&state.threshold.to_le_bytes());
        data.extend_from_slice(&state.time_lock.to_le_bytes());
        data.extend_from_slice(&state.transaction_index.to_le_bytes());
        data.extend_from_slice(&state.stale_transaction_index.to_le_bytes());
    };
    let members = |data: &mut Vec<u8>| {
        data.extend_from_slice(&(state.members.len() as u32).to_le_bytes());
        for member in &state.members {
            data.extend_from_slice(member.key.as_ref());
            data.push(member.permissions);
        }
    };
    match program {
        SquadsProgram::V4 => {
            data.extend_from_slice(&[0xe0, 0x74, 0x79, 0xba, 0x44, 0xa1, 0x4f, 0xec]);
            // The create key.
            data.extend_from_slice(&[1; 32]);
            data.extend_from_slice(&key(state.config_authority));
            numbers(&mut data);
            match state.rent_collector {
                Some(collector) => {
                    data.push(1);
                    data.extend_from_slice(collector.as_ref());
                }
                None => data.push(0),
            }
            // The bump.
            data.push(255);
            members(&mut data);
        }
        SquadsProgram::SmartAccount => {
            data.extend_from_slice(&[0xdf, 0xb3, 0xa3, 0xbe, 0xb1, 0xe0, 0x43, 0xad]);
            // The seed.
            data.extend_from_slice(&1u128.to_le_bytes());
            data.extend_from_slice(&key(state.config_authority));
            numbers(&mut data);
            // No archival authority, archivable after zero, the bump.
            data.push(0);
            data.extend_from_slice(&0u64.to_le_bytes());
            data.push(255);
            members(&mut data);
            // Account utilization, no policy seed, reserved.
            data.extend_from_slice(&[0, 0, 0]);
        }
    }
    RawAccount {
        lamports: 1_000_000,
        data,
        owner: program.program_id(),
        executable: false,
        rent_epoch: 0,
    }
}

/// Holds answers back until a test lets them go, so that it can do something
/// while they are on their way.
#[derive(Default)]
pub struct Gate {
    /// Whether it is held, and who is waiting.
    state: Mutex<(bool, Vec<Waker>)>,
}

impl Gate {
    pub fn hold(&self) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).0 = true;
    }

    pub fn open(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.0 = false;
        for waiting in state.1.drain(..) {
            waiting.wake();
        }
    }

    /// Ready once the gate is open.
    pub async fn pass(&self) {
        poll_fn(|cx| {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if state.0 {
                state.1.push(cx.waker().clone());
                Poll::Pending
            } else {
                Poll::Ready(())
            }
        })
        .await;
    }
}

/// Answers from what it was given. Anything it was not given is absent, not
/// an error, unless a `*_fail` switch says otherwise.
#[derive(Default)]
pub struct FakeRpc {
    /// Every request fails with [`RpcError::Offline`].
    pub offline: bool,
    /// Token account requests are refused.
    pub tokens_fail: bool,
    /// After this many token account requests, each fails with this.
    pub tokens_stop_after: Option<(usize, RpcError)>,
    /// Whose token accounts were asked about, in order.
    pub tokens_asked: Mutex<Vec<Pubkey>>,
    /// Whose token accounts are refused.
    pub tokens_refused_for: Vec<Pubkey>,
    pub balances: HashMap<Pubkey, u64>,
    /// Token accounts by owner.
    pub tokens: HashMap<Pubkey, Vec<DiscoveredTokenAccount>>,
    pub accounts: HashMap<Pubkey, RawAccount>,
    /// By the address searched for and the offset it is searched at.
    pub program_accounts: HashMap<(Pubkey, usize), Vec<(Pubkey, RawAccount)>>,
    /// Addresses a program account search times out for.
    pub program_accounts_fail: Vec<Pubkey>,
    pub simulation: Option<SimulationReply>,
    /// Addresses that were used on chain. Every other one has no history.
    pub used: Vec<Pubkey>,
    /// What each address's history lists, newest first.
    pub history: HashMap<Pubkey, Vec<AddressSignature>>,
    /// After this many listings of an address's history, each fails with this.
    pub history_stop_after: Option<(usize, RpcError)>,
    /// How many listings of an address's history were asked for.
    pub history_asked: AtomicUsize,
    /// Landed transactions by signature. Any other is not found.
    pub landed: HashMap<TxId, LandedTx>,
    /// The signatures whose transaction was read, in order.
    pub landed_asked: Mutex<Vec<TxId>>,
    pub rewards: Vec<StakeReward>,
    /// Statuses returned by [`SolanaRpc::get_signature_statuses`].
    pub signature_statuses: Mutex<HashMap<TxId, Option<SignatureStatus>>>,
    /// Statuses only [`SolanaRpc::search_signature_statuses`] returns: of
    /// transactions a node has kept, but not among its recent ones.
    pub kept_statuses: Mutex<HashMap<TxId, SignatureStatus>>,
    /// What a search of the kept statuses ends in, when not an answer.
    pub search_fails: Mutex<Option<RpcError>>,
    /// Block height returned by [`SolanaRpc::get_block_height`].
    pub block_height: AtomicU64,
    /// The slot [`SolanaRpc::get_epoch_info`] answers at, when it is past
    /// `slot`: as when a node ahead of this one answers it.
    pub tip_slot: AtomicU64,
    /// The newest slot the node has seen. A read that asks for a later one
    /// is answered [`RpcError::Behind`]. Zero answers at the slot asked for.
    pub slot: AtomicU64,
    /// The slot each read that can ask for one asked for.
    pub since: Mutex<Vec<u64>>,
    pub asked: AtomicUsize,
    /// How many requests read whole accounts' data: every account read but
    /// [`SolanaRpc::get_account_heads`].
    pub whole_reads: AtomicUsize,
    /// What a send ends in, when not the signature.
    pub send_fails: Mutex<Option<RpcError>>,
    /// Held, it keeps back simulations and new blockhashes.
    pub gate: Gate,
}

impl FakeRpc {
    pub fn with_balance(mut self, pubkey: Pubkey, lamports: u64) -> Self {
        self.balances.insert(pubkey, lamports);
        self
    }

    pub fn with_tokens(mut self, owner: Pubkey, tokens: Vec<DiscoveredTokenAccount>) -> Self {
        self.tokens.insert(owner, tokens);
        self
    }

    pub fn with_account(mut self, pubkey: Pubkey, account: RawAccount) -> Self {
        self.accounts.insert(pubkey, account);
        self
    }

    pub fn with_program_accounts(
        mut self,
        address: Pubkey,
        offset: usize,
        rows: Vec<(Pubkey, RawAccount)>,
    ) -> Self {
        self.program_accounts.insert((address, offset), rows);
        self
    }

    pub fn failing_program_accounts(mut self, address: Pubkey) -> Self {
        self.program_accounts_fail.push(address);
        self
    }

    pub fn with_signature_status(self, signature: TxId, status: SignatureStatus) -> Self {
        self.set_signature_status(signature, Some(status));
        self
    }

    pub fn with_block_height(self, height: u64) -> Self {
        self.block_height.store(height, Ordering::SeqCst);
        self
    }

    /// Make every send end in `err`, or with `None`, succeed again.
    pub fn set_send_fails(&self, err: Option<RpcError>) {
        *self
            .send_fails
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = err;
    }

    /// Update a signature's status while a tracker is polling.
    pub fn set_signature_status(&self, signature: TxId, status: Option<SignatureStatus>) {
        self.signature_statuses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(signature, status);
    }

    /// Leave `signature` to a search of the kept statuses, out of the recent ones.
    pub fn keep_signature_status(&self, signature: TxId, status: SignatureStatus) {
        self.set_signature_status(signature, None);
        self.kept_statuses
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(signature, status);
    }

    /// Make every search of the kept statuses end in `err`, or with `None`,
    /// answer again.
    pub fn set_search_fails(&self, err: Option<RpcError>) {
        *self
            .search_fails
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = err;
    }

    pub fn set_block_height(&self, height: u64) {
        self.block_height.store(height, Ordering::SeqCst);
    }

    /// How many requests were made.
    pub fn asked(&self) -> usize {
        self.asked.load(Ordering::Relaxed)
    }

    /// How many requests read whole accounts.
    pub fn whole_reads(&self) -> usize {
        self.whole_reads.load(Ordering::Relaxed)
    }

    fn count(&self) -> Result<(), RpcError> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        if self.offline {
            return Err(RpcError::Offline);
        }
        Ok(())
    }

    /// The slot a read that asked for `min_slot` is answered at.
    fn answer_at(&self, min_slot: u64) -> Result<u64, RpcError> {
        self.since
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(min_slot);
        match self.slot.load(Ordering::Relaxed) {
            0 => Ok(min_slot),
            seen if min_slot > seen => Err(RpcError::Behind),
            seen => Ok(seen),
        }
    }

    fn lamports_of(&self, pubkey: &Pubkey) -> Option<u64> {
        self.balances
            .get(pubkey)
            .copied()
            .or_else(|| self.accounts.get(pubkey).map(|account| account.lamports))
    }
}

/// The all-zeros signature, as an id.
fn no_signature() -> TxId {
    TxId::Signature(solana_signature::Signature::default())
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait(?Send))]
impl SolanaRpc for FakeRpc {
    async fn get_balance(&self, pubkey: &Pubkey) -> Result<u64, RpcError> {
        self.count()?;
        Ok(self.lamports_of(pubkey).unwrap_or(0))
    }

    async fn get_account(&self, pubkey: &Pubkey) -> Result<Option<RawAccount>, RpcError> {
        self.count()?;
        self.whole_reads.fetch_add(1, Ordering::Relaxed);
        Ok(self.accounts.get(pubkey).cloned())
    }

    /// One request, as a node answers for many accounts at once. Asking for
    /// none asks nothing.
    async fn get_accounts(&self, pubkeys: &[Pubkey]) -> Result<Vec<Option<RawAccount>>, RpcError> {
        if pubkeys.is_empty() {
            return Ok(Vec::new());
        }
        self.count()?;
        self.whole_reads.fetch_add(1, Ordering::Relaxed);
        self.gate.pass().await;
        Ok(pubkeys
            .iter()
            .map(|pubkey| self.accounts.get(pubkey).cloned())
            .collect())
    }

    /// One request, as [`Self::get_accounts`], that is not a whole read.
    async fn get_account_heads(
        &self,
        pubkeys: &[Pubkey],
        len: usize,
    ) -> Result<Vec<Option<(RawAccount, usize)>>, RpcError> {
        if pubkeys.is_empty() {
            return Ok(Vec::new());
        }
        self.count()?;
        self.gate.pass().await;
        Ok(pubkeys
            .iter()
            .map(|pubkey| {
                self.accounts.get(pubkey).map(|account| {
                    let mut account = account.clone();
                    let whole = account.data.len();
                    account.data.truncate(len);
                    (account, whole)
                })
            })
            .collect())
    }

    async fn get_lamports(&self, pubkeys: &[Pubkey]) -> Result<Vec<Option<u64>>, RpcError> {
        if pubkeys.is_empty() {
            return Ok(Vec::new());
        }
        self.count()?;
        Ok(pubkeys.iter().map(|key| self.lamports_of(key)).collect())
    }

    async fn get_lamports_since(
        &self,
        pubkeys: &[Pubkey],
        min_slot: u64,
    ) -> Result<(u64, Vec<Option<u64>>), RpcError> {
        if pubkeys.is_empty() {
            return Ok((min_slot, Vec::new()));
        }
        self.count()?;
        let slot = self.answer_at(min_slot)?;
        Ok((
            slot,
            pubkeys.iter().map(|key| self.lamports_of(key)).collect(),
        ))
    }

    async fn get_token_accounts_by_owner(
        &self,
        owner: &Pubkey,
    ) -> Result<Vec<DiscoveredTokenAccount>, RpcError> {
        self.count()?;
        if self.tokens_fail {
            return Err(RpcError::Message("token accounts are not served".into()));
        }
        Ok(self.tokens.get(owner).cloned().unwrap_or_default())
    }

    async fn get_token_accounts_by_owner_since(
        &self,
        owner: &Pubkey,
        min_slot: u64,
    ) -> Result<Vec<DiscoveredTokenAccount>, RpcError> {
        self.count()?;
        self.answer_at(min_slot)?;
        self.tokens_asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(*owner);
        if let Some((after, err)) = &self.tokens_stop_after {
            if self.asked() > *after {
                return Err(err.clone());
            }
        }
        if self.tokens_fail || self.tokens_refused_for.contains(owner) {
            return Err(RpcError::Message("token accounts are not served".into()));
        }
        Ok(self.tokens.get(owner).cloned().unwrap_or_default())
    }

    async fn get_program_accounts(
        &self,
        _program: &Pubkey,
        _data_size: u64,
        offset: usize,
        address: &Pubkey,
    ) -> Result<Vec<(Pubkey, RawAccount)>, RpcError> {
        self.count()?;
        if self.program_accounts_fail.contains(address) {
            return Err(RpcError::Timeout);
        }
        Ok(self
            .program_accounts
            .get(&(*address, offset))
            .cloned()
            .unwrap_or_default())
    }

    async fn get_latest_blockhash(&self) -> Result<Hash, RpcError> {
        self.get_latest_blockhash_with_height()
            .await
            .map(|(hash, _)| hash)
    }

    async fn get_latest_blockhash_with_height(&self) -> Result<(Hash, u64), RpcError> {
        self.gate.pass().await;
        self.count()?;
        Ok((Hash::new_from_array([9; 32]), 150))
    }

    async fn get_block_height(&self) -> Result<u64, RpcError> {
        self.count()?;
        Ok(self.block_height.load(Ordering::SeqCst))
    }

    async fn is_blockhash_valid(&self, _blockhash: &Hash) -> Result<bool, RpcError> {
        self.count()?;
        Ok(true)
    }

    /// Answers a v2 transaction with the hash of its message, and any other
    /// with the all-zeros signature.
    async fn send_transaction(&self, wire: &[u8]) -> Result<TxId, RpcError> {
        self.count()?;
        let fails = self
            .send_fails
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        match fails {
            Some(err) => Err(err),
            None => Ok(wallet_core::parse_wire(wire)
                .ok()
                .and_then(|view| view.message_hash())
                .unwrap_or_else(no_signature)),
        }
    }

    async fn get_signature_statuses(
        &self,
        signatures: &[TxId],
    ) -> Result<Vec<Option<SignatureStatus>>, RpcError> {
        self.count()?;
        let statuses = self
            .signature_statuses
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        Ok(signatures
            .iter()
            .map(|sig| statuses.get(sig).cloned().unwrap_or(None))
            .collect())
    }

    async fn search_signature_statuses(
        &self,
        signatures: &[TxId],
    ) -> Result<(u64, Vec<Option<SignatureStatus>>), RpcError> {
        let recent = self.get_signature_statuses(signatures).await?;
        let fails = self
            .search_fails
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(err) = fails {
            return Err(err);
        }
        let kept = self
            .kept_statuses
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let found = signatures
            .iter()
            .zip(recent)
            .map(|(signature, recent)| recent.or_else(|| kept.get(signature).cloned()))
            .collect();
        Ok((self.slot.load(Ordering::SeqCst), found))
    }

    async fn get_signatures_for_address(
        &self,
        address: &Pubkey,
        limit: usize,
    ) -> Result<Vec<TxId>, RpcError> {
        self.count()?;
        Ok(if self.used.contains(address) {
            vec![no_signature(); limit.min(1)]
        } else {
            Vec::new()
        })
    }

    async fn get_address_history(
        &self,
        address: &Pubkey,
        limit: usize,
        before: Option<&TxId>,
    ) -> Result<Vec<AddressSignature>, RpcError> {
        self.count()?;
        let asked = self.history_asked.fetch_add(1, Ordering::Relaxed);
        if let Some((after, err)) = &self.history_stop_after {
            if asked >= *after {
                return Err(err.clone());
            }
        }
        let mut listed = self.history.get(address).cloned().unwrap_or_default();
        if let Some(before) = before {
            let after = listed
                .iter()
                .position(|item| item.signature == *before)
                .map_or(listed.len(), |at| at + 1);
            listed.drain(..after);
        }
        listed.truncate(limit);
        Ok(listed)
    }

    async fn get_landed_transaction(&self, signature: &TxId) -> Result<Option<LandedTx>, RpcError> {
        self.count()?;
        self.landed_asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(*signature);
        Ok(self.landed.get(signature).cloned())
    }

    async fn simulate(&self, _request: &SimulationRequest) -> Result<SimulationReply, RpcError> {
        self.gate.pass().await;
        self.count()?;
        self.simulation
            .clone()
            .ok_or_else(|| RpcError::Message("no simulation was set up".into()))
    }

    async fn get_epoch_info(&self) -> Result<EpochInfo, RpcError> {
        self.count()?;
        Ok(EpochInfo {
            epoch: 20,
            slot_index: 108_000,
            slots_in_epoch: 432_000,
            slot: self
                .slot
                .load(Ordering::SeqCst)
                .max(self.tip_slot.load(Ordering::SeqCst)),
            block_height: self.block_height.load(Ordering::SeqCst),
        })
    }

    async fn get_rent_exemption(&self, _data_len: usize) -> Result<u64, RpcError> {
        self.count()?;
        Ok(2_282_880)
    }

    async fn get_stake_minimum_delegation(&self) -> Result<u64, RpcError> {
        self.count()?;
        Ok(1_000_000_000)
    }

    async fn get_stake_rewards(
        &self,
        _accounts: &[Pubkey],
        _epoch: u64,
    ) -> Result<Vec<StakeReward>, RpcError> {
        self.count()?;
        Ok(self.rewards.clone())
    }
}

/// An initialized nonce account of `authority`, and the value it holds.
pub fn nonce_account(authority: Pubkey) -> (RawAccount, Hash) {
    let durable = DurableNonce::default();
    let versions = Versions::new(State::Initialized(Data::new(authority, durable, 5000)));
    let account = RawAccount {
        lamports: 1,
        data: wincode::serialize(&versions).unwrap(),
        owner: SYSTEM_PROGRAM_ID,
        executable: false,
        rent_epoch: 0,
    };
    (account, *durable.as_hash())
}

/// An initialized, undelegated stake account holding `sol` SOL.
pub fn stake_account(staker: Pubkey, withdrawer: Pubkey, sol: u64) -> RawAccount {
    let meta = Meta {
        authorized: Authorized { staker, withdrawer },
        lockup: Lockup::default(),
        ..Meta::default()
    };
    let mut data = wincode::serialize(&StakeStateV2::Initialized(meta)).unwrap();
    data.resize(StakeStateV2::size_of(), 0);
    RawAccount {
        lamports: sol * 1_000_000_000,
        data,
        owner: STAKE_PROGRAM_ID,
        executable: false,
        rent_epoch: 0,
    }
}

/// An initialized mint of `program` with `decimals`, and no extensions.
pub fn mint_account(program: Pubkey, decimals: u8) -> RawAccount {
    let mut data = vec![0u8; 82];
    data[44] = decimals;
    data[45] = 1;
    RawAccount {
        lamports: 1,
        data,
        owner: program,
        executable: false,
        rent_epoch: 0,
    }
}

/// An initialized token account of `program` for `mint`, which `owner` may
/// move, holding `amount`.
pub fn token_account(program: Pubkey, mint: Pubkey, owner: Pubkey, amount: u64) -> RawAccount {
    let mut data = vec![0u8; 165];
    data[0..32].copy_from_slice(mint.as_ref());
    data[32..64].copy_from_slice(owner.as_ref());
    data[64..72].copy_from_slice(&amount.to_le_bytes());
    data[108] = 1;
    RawAccount {
        lamports: 1,
        data,
        owner: program,
        executable: false,
        rent_epoch: 0,
    }
}

/// The stake history sysvar, with nothing recorded.
pub fn stake_history_account() -> RawAccount {
    RawAccount {
        lamports: 1,
        data: wincode::serialize(&StakeHistory::default()).unwrap(),
        owner: pk(0),
        executable: false,
        rent_epoch: 0,
    }
}

/// The System program's transfer of 5 lamports from `from` to `to`.
pub fn transfer_instruction(from: Pubkey, to: Pubkey) -> solana_instruction::Instruction {
    solana_instruction::Instruction {
        program_id: SYSTEM_PROGRAM_ID,
        accounts: vec![
            solana_instruction::AccountMeta::new(from, true),
            solana_instruction::AccountMeta::new(to, false),
        ],
        data: vec![2, 0, 0, 0, 5, 0, 0, 0, 0, 0, 0, 0],
    }
}

/// A transfer of 5 lamports from `from`, which pays, to `to`.
pub fn transfer(from: Pubkey, to: Pubkey) -> DecodedTx {
    let wire = compile_v1(
        from,
        vec![transfer_instruction(from, to)],
        None,
        Some(Hash::default()),
    )
    .unwrap()
    .wire;
    decode_v1_transaction(&wire).unwrap()
}

/// A transfer out of the wallet of the Ed25519 Vector `key`, wrapped for its
/// account at nonce `[4; 32]` with `pk(2)` paying, as
/// [`vector_ed25519_account`] holds it: the wire, and the account.
pub fn vector_transfer(key: &[u8]) -> (Vec<u8>, Pubkey) {
    use wallet_core::vector::{address, system_pda, SchemeId, PROGRAM_ID};
    let account = address(&PROGRAM_ID, SchemeId::Ed25519, key).unwrap();
    let wire = wallet_core::relay::wrap_for_vector(
        &transfer(system_pda(&account), pk(5)),
        &[wallet_core::relay::VectorWrap {
            account,
            scheme: SchemeId::Ed25519,
            nonce: [4; 32],
            update: None,
        }],
        pk(2),
        Hash::default(),
        100,
    )
    .unwrap();
    (wire, account)
}

/// The finished account of the Ed25519 Vector wallet of `key`, at nonce
/// `[4; 32]`, holding `holds`: `key` itself, or another key it was moved to.
pub fn vector_ed25519_account(key: &[u8], holds: &[u8]) -> RawAccount {
    use wallet_core::vector::{seed, SchemeId, HEADER_LEN, PROGRAM_ID};
    let mut data = vec![0u8; SchemeId::Ed25519.account_len()];
    data[..32].copy_from_slice(&[4; 32]);
    data[32..64].copy_from_slice(&seed(SchemeId::Ed25519, key));
    data[64..96].copy_from_slice(SchemeId::Ed25519.verifier().as_ref());
    crate::testing::vector_lens(&mut data, SchemeId::Ed25519);
    data[96..104].copy_from_slice(&3u64.to_le_bytes());
    data[HEADER_LEN..].copy_from_slice(holds);
    RawAccount {
        lamports: 900,
        data,
        owner: PROGRAM_ID,
        executable: false,
        rent_epoch: 0,
    }
}

/// Write the lengths a Vector account's header keeps for `scheme`, as the
/// program does: its first key's (bytes 106..108) and its state's
/// (108..110).
pub fn vector_lens(data: &mut [u8], scheme: wallet_core::vector::SchemeId) {
    data[106..108].copy_from_slice(&(scheme.initial_key_len() as u16).to_le_bytes());
    data[108..110].copy_from_slice(&scheme.state_len().to_le_bytes());
}

/// A legacy transfer of 5 lamports from `from`, which pays, to `to`, laid
/// out by hand with its one signature slot empty.
pub fn legacy_transfer(from: Pubkey, to: Pubkey) -> Vec<u8> {
    let mut wire = vec![1u8];
    wire.extend_from_slice(&[0u8; 64]);
    wire.extend_from_slice(&[1, 0, 1, 3]);
    for key in [from, to, SYSTEM_PROGRAM_ID] {
        wire.extend_from_slice(key.as_ref());
    }
    wire.extend_from_slice(Hash::default().as_ref());
    wire.extend_from_slice(&[1, 2, 2, 0, 1, 12]);
    wire.extend_from_slice(&2u32.to_le_bytes());
    wire.extend_from_slice(&5u64.to_le_bytes());
    wire
}

/// A v2 transfer (SIMD-0759) to `to`, paid and signed by the ML-DSA-44 key
/// of `seed` at its own address: the transaction a typed signer wallet
/// sends, named by the hash of its message.
pub fn v2_transfer(seed: u8, to: Pubkey) -> Vec<u8> {
    use wallet_core::{MlDsa44Keypair, MlDsa44Signer, TypedSigners, WalletSigner};
    let key = MlDsa44Signer::from_keypair(MlDsa44Keypair::from_seed(&[seed; 32]).unwrap());
    let mut typed = TypedSigners::new();
    typed.insert(key.description()).unwrap();
    let unsigned = wallet_core::compile_for_signers(
        key.pubkey(),
        vec![transfer_instruction(key.pubkey(), to)],
        None,
        Some(Hash::new_from_array([1; 32])),
        wallet_core::ComputeBudgetSpec::default(),
        &typed,
    )
    .unwrap()
    .wire;
    let signers: [&dyn WalletSigner; 1] = [&key];
    wallet_core::apply_local_signatures(&unsigned, &signers).unwrap()
}

//! Vector wallets on the local chain, and the app's path for them: a site's
//! transaction, the rebuild, signing on this device or another, the chain.

use super::node::Node;
use super::{logs, Chain, Landed, SOL};
use solana_pubkey::Pubkey;
use std::future::Future;
use std::sync::Mutex;
use wallet_core::adapt::{plan_adaptation, Adapted};
use wallet_core::protocol::{decode_object, encode_object, QrObject, Signed as SignedObject};
use wallet_core::relay::{
    accept_signature_in, vector_signature_objects, AuthContext, VectorContext,
};
use wallet_core::vector::{
    address, keys_to_sign_with, local_vector_keys, FloorsFrom, LeafMarks, SchemeId, VectorAccount,
    XmssRetryCache, PROGRAM_ID,
};
use wallet_core::{
    apply_local_signatures, decode_v1_transaction, Authority, Instruction, KeypairSigner,
    MemoryStore, SecretBytes, SeedId, SeedRecord, Vault, WalletId, WalletRecord, WalletSigner,
};
use wallet_flows::compile::compile_fresh;
use wallet_flows::sign::{sign_with, Signed, VectorSigning};

/// Copy the desk's wallets and accounts into `vault`, as the app's vault
/// holds them, before a press.
fn put_in(vault: &mut Vault<MemoryStore>, wallets: &[WalletRecord], seeds: &[SeedRecord]) {
    let data = vault.data_mut().unwrap();
    data.wallets = wallets.to_vec();
    data.seeds = seeds.to_vec();
}

/// What a press left in `vault`.
fn take_out(vault: &Vault<MemoryStore>) -> (Vec<WalletRecord>, Vec<SeedRecord>) {
    let data = vault.data().unwrap();
    (data.wallets.clone(), data.seeds.clone())
}

pub fn run<T>(flow: impl Future<Output = T>) -> T {
    pollster::block_on(flow)
}

/// An Ed25519 key whose Vector account exists on the chain, and whose
/// wallet address (the account's system PDA) holds one SOL.
pub struct Account {
    pub key: KeypairSigner,
    /// The wallet's address: the account's system PDA.
    pub address: Pubkey,
    /// The Vector account, which keeps the key and the nonce.
    pub account: Pubkey,
    pub wallet: WalletId,
}

/// A Vector wallet whose key is in the desk's vault.
pub struct HeldAccount {
    /// The wallet's address: the account's system PDA.
    pub address: Pubkey,
    /// The Vector account, which keeps the key and the nonce.
    pub account: Pubkey,
    pub wallet: WalletId,
}

/// The online device: a hot wallet that pays, its Vector wallets, the chain.
pub struct Desk {
    pub node: Node,
    pub payer: KeypairSigner,
    pub wallets: Vec<WalletRecord>,
    pub xmss_retries: XmssRetryCache,
    /// The accounts of the vault: recovery phrases kept once, whose wallets
    /// are among `wallets`.
    pub seeds: Vec<SeedRecord>,
    /// What the app's hash-based keys have signed, outside the vault.
    pub leaf_marks: LeafMarks<MemoryStore>,
    /// A vault the wallets are copied into for each press of Sign, so leaves
    /// are reserved as the app reserves them. Made on the first press.
    vault: Option<Vault<MemoryStore>>,
    /// The Vector accounts this device set up: what its history would show.
    set_up: std::cell::RefCell<Vec<Pubkey>>,
}

impl Desk {
    pub fn new() -> Self {
        let mut chain = Chain::new();
        let payer = KeypairSigner::new_random();
        chain.fund(&payer.pubkey(), 10 * SOL);
        let fees = WalletRecord::from_keypair_seed("Fees", payer.seed_bytes());
        Self {
            node: Node(Mutex::new(chain)),
            payer,
            wallets: vec![fees],
            seeds: Vec::new(),
            xmss_retries: XmssRetryCache::default(),
            leaf_marks: LeafMarks::open(MemoryStore::new()),
            vault: None,
            set_up: std::cell::RefCell::new(Vec::new()),
        }
    }

    pub fn chain(&self) -> std::sync::MutexGuard<'_, Chain> {
        self.node.chain()
    }

    /// An Ed25519 Vector wallet whose account is initialized and funded. Its
    /// key is kept in its record when `here`, and is on another device otherwise.
    pub fn add_vector(&mut self, label: &str, here: bool) -> Account {
        let key = KeypairSigner::new_random();
        let bytes = key.pubkey().to_bytes().to_vec();
        let (account, address) = self.init_vector(SchemeId::Ed25519, &bytes);
        let authority = if here { held(&key) } else { Authority::Outside };
        let id = self.push_vector(label, SchemeId::Ed25519, bytes, authority);
        Account {
            key,
            address,
            account,
            wallet: id,
        }
    }

    /// An ML-DSA-44 Vector wallet with its secret kept here, fully grown.
    pub fn add_mldsa(&mut self, label: &str) -> HeldAccount {
        let (public, secret) = wallet_core::vector::new_mldsa44_authority();
        let (account, address) = self.init_vector(SchemeId::MlDsa44, &public);
        let id = self.push_vector(
            label,
            SchemeId::MlDsa44,
            public,
            Authority::Held {
                secret: SecretBytes(secret),
                next_leaf: 0,
            },
        );
        HeldAccount {
            address,
            account,
            wallet: id,
        }
    }

    /// A MAYO-2 Vector wallet with its secret (the 24-byte seed) kept here,
    /// its account created by all its transactions.
    pub fn add_mayo2(&mut self, label: &str) -> HeldAccount {
        let (public, secret) = wallet_core::vector::new_mayo2_authority();
        let (account, address) = self.init_vector(SchemeId::Mayo2, &public);
        let id = self.push_vector(
            label,
            SchemeId::Mayo2,
            public,
            Authority::Held {
                secret: SecretBytes(secret),
                next_leaf: 0,
            },
        );
        HeldAccount {
            address,
            account,
            wallet: id,
        }
    }

    /// A Falcon-512 Vector wallet with its secret kept here.
    pub fn add_falcon(&mut self, label: &str) -> HeldAccount {
        let (public, secret) = wallet_core::vector::new_falcon512_authority();
        let (account, address) = self.init_vector(SchemeId::Falcon512, &public);
        let id = self.push_vector(
            label,
            SchemeId::Falcon512,
            public,
            Authority::Held {
                secret: SecretBytes(secret),
                next_leaf: 0,
            },
        );
        HeldAccount {
            address,
            account,
            wallet: id,
        }
    }

    /// An XMSS Vector wallet with its seed kept here.
    pub fn add_xmss(&mut self, label: &str) -> HeldAccount {
        let (public, secret) = wallet_core::vector::new_xmss_authority();
        let (account, address) = self.init_vector(SchemeId::Xmss, &public);
        let id = self.push_vector(
            label,
            SchemeId::Xmss,
            public,
            Authority::Held {
                secret: SecretBytes(secret),
                next_leaf: 0,
            },
        );
        HeldAccount {
            address,
            account,
            wallet: id,
        }
    }

    /// An XMSS Vector wallet whose keys are made from `phrase`.
    pub fn add_xmss_phrase(&mut self, label: &str, phrase: &str) -> HeldAccount {
        self.add_phrase(label, SchemeId::Xmss, phrase)
    }

    /// A Vector wallet of `scheme` whose key is made from `phrase`.
    pub fn add_phrase(&mut self, label: &str, scheme: SchemeId, phrase: &str) -> HeldAccount {
        let mut wallet =
            WalletRecord::vector_from_phrase(label, scheme, PROGRAM_ID, phrase, false).unwrap();
        wallet.kind.set_fee_payer(Some(self.wallets[0].id));
        let key = wallet.kind.vector_settings().unwrap().key.to_vec();
        let (account, address) = self.init_vector(scheme, &key);
        let id = wallet.id;
        self.wallets.push(wallet);
        HeldAccount {
            address,
            account,
            wallet: id,
        }
    }

    /// An account of `phrase`, as Add wallet keeps one: its words made on
    /// this device when `made_here`, typed in otherwise.
    pub fn add_account(&mut self, label: &str, phrase: &str, made_here: bool) -> SeedId {
        let seed = wallet_core::Bip39Seed::from_phrase(phrase, "").unwrap();
        let vault = self.vault.get_or_insert_with(|| {
            let mut vault = Vault::new(MemoryStore::new());
            vault.create("desk").unwrap();
            vault
        });
        put_in(vault, &self.wallets, &self.seeds);
        let id = vault
            .data_mut()
            .unwrap()
            .add_seed(label, &seed, made_here)
            .unwrap();
        (self.wallets, self.seeds) = take_out(vault);
        id
    }

    /// This device is lost, and its account with it: another device has
    /// never signed for `seed`, nor kept its wallets. They are gone here,
    /// with every mark.
    pub fn lose_account(&mut self, seed: SeedId) {
        self.wallets.retain(|wallet| {
            wallet
                .source
                .as_ref()
                .is_none_or(|source| source.seed != seed)
        });
        self.seeds.retain(|record| record.id != seed);
        self.leaf_marks = LeafMarks::open(MemoryStore::new());
        self.xmss_retries = XmssRetryCache::default();
        self.set_up.borrow_mut().clear();
    }

    /// Another device sets up the XMSS account of `key`, which takes no
    /// signature of it: this device's history does not have it.
    pub fn set_up_elsewhere(&self, key: &[u8]) -> (Pubkey, Pubkey) {
        self.init_vector(SchemeId::Xmss, key)
    }

    /// Add number `sub`'s XMSS wallet of the account `seed` as the
    /// account's + does: the chain is read (`read_xmss_chain`), how it comes
    /// in decided (`xmss_arrival`), the wallet added fresh or restored
    /// (`open_kind_as`), with `answer` when the person is asked (a question
    /// with no answer given fails the test), and the account's state taken
    /// (`adopt_account_state`). The desk's hot wallet pays its fees.
    pub fn add_account_xmss(
        &mut self,
        seed: SeedId,
        sub: u32,
        answer: Option<bool>,
    ) -> (wallet_core::vector::XmssArrival, WalletId) {
        self.add_account_xmss_while(seed, sub, answer, |_| {})
    }

    /// [`Self::add_account_xmss`], with `while_asked` done while the person
    /// reads the question. Their answer is taken as `open_xmss` takes it:
    /// the chain is read again, and a key in use now makes the wallet
    /// restored whatever they said.
    pub fn add_account_xmss_while(
        &mut self,
        seed: SeedId,
        sub: u32,
        answer: Option<bool>,
        while_asked: impl FnOnce(&Self),
    ) -> (wallet_core::vector::XmssArrival, WalletId) {
        use wallet_core::vector::XmssArrival;
        let mut taken = self.vault.take().unwrap_or_else(|| {
            let mut vault = Vault::new(MemoryStore::new());
            vault.create("desk").unwrap();
            vault
        });
        let vault = &mut taken;
        put_in(vault, &self.wallets, &self.seeds);
        let first_key = vault.data().unwrap().xmss_first_key(seed, sub).unwrap();
        let arrival_now = |desk: &Self, vault: &Vault<MemoryStore>| {
            let (chain, state) = run(wallet_flows::vector::read_xmss_chain(
                &desk.node, &first_key,
            ))
            .unwrap();
            let account = wallet_core::vector::xmss_account(&first_key).unwrap();
            let arrival = wallet_core::vector::xmss_arrival(
                vault.data().unwrap(),
                &desk.leaf_marks,
                seed,
                &first_key,
                &chain,
                desk.set_up.borrow().contains(&account),
            )
            .unwrap();
            (arrival, state)
        };
        let (arrival, first_state) = arrival_now(self, vault);
        // As the app's `open_xmss`: asked, the chain is read again as the
        // person answers, and `xmss_answered` decides as it does there.
        let (again, state) = match arrival {
            XmssArrival::Ask(_) => {
                answer.unwrap_or_else(|| panic!("asked: {arrival:?}"));
                // While the person reads the question the chain may move.
                while_asked(self);
                let (again, now) = arrival_now(self, vault);
                (Some(again), now)
            }
            XmssArrival::Restored(_) => (None, first_state),
        };
        let answer = again.map(|_| answer.expect("asked"));
        let (restored, _) =
            wallet_flows::vector::xmss_answered(arrival, answer, again, true).unwrap();
        let kind = wallet_core::SeedKind::Vector {
            scheme: SchemeId::Xmss,
        };
        let payer = self.wallets[0].id;
        let data = vault.data_mut().unwrap();
        let added = data
            .open_kind_as(seed, sub, kind, "Account · XMSS", Some(restored))
            .unwrap();
        let wallet = *added.last().unwrap();
        data.wallets
            .iter_mut()
            .find(|record| record.id == wallet)
            .unwrap()
            .kind
            .set_fee_payer(Some(payer));
        if let Some(state) = state {
            let found = vault
                .data()
                .unwrap()
                .search_vector_key(&Pubkey::new_from_array(state.account), &state.key);
            wallet_core::vector::adopt_account_state_found(
                vault,
                &mut self.leaf_marks,
                &state,
                found.as_ref(),
                None,
            )
            .unwrap();
        }
        (self.wallets, self.seeds) = take_out(vault);
        self.vault = Some(taken);
        (arrival, wallet)
    }

    /// Create the account of the XMSS wallet `wallet` with the key it holds
    /// now, paid by the desk's hot wallet, and fund its address with one SOL.
    pub fn initialize_xmss(&self, wallet: WalletId) -> HeldAccount {
        let key = self
            .wallets
            .iter()
            .find(|w| w.id == wallet)
            .and_then(|w| w.kind.vector_settings())
            .unwrap()
            .key
            .to_vec();
        let (account, address) = self.init_vector(SchemeId::Xmss, &key);
        self.set_up.borrow_mut().push(account);
        HeldAccount {
            address,
            account,
            wallet,
        }
    }

    /// This device is lost: `wallet` is typed in again from `phrase` on a
    /// device that has never signed for it.
    pub fn restore_from_phrase(&mut self, wallet: WalletId, phrase: &str) {
        let at = self.wallets.iter().position(|w| w.id == wallet).unwrap();
        let label = self.wallets[at].label.clone();
        let scheme = self.wallets[at].kind.vector_settings().unwrap().scheme;
        let mut restored =
            WalletRecord::vector_from_phrase(label, scheme, PROGRAM_ID, phrase, true).unwrap();
        restored.id = wallet;
        restored.kind.set_fee_payer(Some(self.wallets[0].id));
        self.wallets[at] = restored;
        self.leaf_marks = LeafMarks::open(MemoryStore::new());
        self.xmss_retries = XmssRetryCache::default();
    }

    /// What the online device reads of `account` and shows as a QR, taken
    /// in by the device that holds the key.
    pub fn adopt_state(
        &mut self,
        wallet: WalletId,
        account: &Pubkey,
    ) -> wallet_core::vector::Adopted {
        self.try_adopt(wallet, account, |_| {}).unwrap()
    }

    /// [`Self::adopt_state`], with the account said to be at `nonce`.
    pub fn adopt_told_state(
        &mut self,
        wallet: WalletId,
        account: &Pubkey,
        nonce: [u8; 32],
    ) -> wallet_core::vector::Adopted {
        self.try_adopt(wallet, account, |state| state.nonce = nonce)
            .unwrap()
    }

    /// [`Self::adopt_state`], with what the chain says changed by `told`
    /// first, as an online device that is wrong or lies would show it. The
    /// state comes with no proof of the move that left the account there,
    /// as from a device before proofs (kind 9): see
    /// [`Self::adopt_state_with_proof`].
    pub fn try_adopt(
        &mut self,
        wallet: WalletId,
        account: &Pubkey,
        told: impl FnOnce(&mut wallet_core::protocol::AccountState),
    ) -> Result<wallet_core::vector::Adopted, String> {
        let state = self.state_of(wallet, account, told);
        self.adopt_with(&state, None)
    }

    /// What the online device reads of `account` and shows as a QR, with
    /// the proof of the move that left it there when it moved
    /// (`wallet_flows::vector::read_move_proof`), taken in by the device
    /// that holds the key.
    pub fn adopt_state_with_proof(
        &mut self,
        wallet: WalletId,
        account: &Pubkey,
    ) -> wallet_core::vector::Adopted {
        let state = self.state_of(wallet, account, |_| {});
        let proof = self.proof_of(wallet, &state);
        self.adopt_with(&state, proof.as_ref()).unwrap()
    }

    /// The state of `account` as the online device reads it, changed by
    /// `told`.
    pub fn state_of(
        &mut self,
        wallet: WalletId,
        account: &Pubkey,
        told: impl FnOnce(&mut wallet_core::protocol::AccountState),
    ) -> wallet_core::protocol::AccountState {
        let read =
            VectorAccount::parse(&PROGRAM_ID, &self.chain().account(account).unwrap()).unwrap();
        let mut state =
            wallet_core::vector::account_state(account, &read, &self.created_with(wallet));
        told(&mut state);
        state
    }

    /// The key `wallet`'s account was created with.
    fn created_with(&self, wallet: WalletId) -> Vec<u8> {
        self.wallets
            .iter()
            .find(|w| w.id == wallet)
            .and_then(|w| w.kind.vector_settings())
            .unwrap()
            .key
            .to_vec()
    }

    /// What the node shows of the move that left the account at `state`,
    /// as the app reads it (`read_move_proof`), when it wants one.
    pub fn proof_of(
        &self,
        wallet: WalletId,
        state: &wallet_core::protocol::AccountState,
    ) -> Option<wallet_core::protocol::MoveProof> {
        if !wallet_flows::vector::wants_move_proof(state, &self.created_with(wallet)) {
            return None;
        }
        run(wallet_flows::vector::read_move_proof(
            &self.node,
            state,
            &[],
        ))
        .unwrap()
    }

    pub fn adopt_with(
        &mut self,
        state: &wallet_core::protocol::AccountState,
        proof: Option<&wallet_core::protocol::MoveProof>,
    ) -> Result<wallet_core::vector::Adopted, String> {
        let vault = self.vault.get_or_insert_with(|| {
            let mut vault = Vault::new(MemoryStore::new());
            vault.create("desk").unwrap();
            vault
        });
        put_in(vault, &self.wallets, &self.seeds);
        let adopted = wallet_core::vector::adopt_account_state_found(
            vault,
            &mut self.leaf_marks,
            state,
            None,
            proof,
        )
        .map_err(|err| err.to_string());
        (self.wallets, self.seeds) = take_out(vault);
        adopted
    }

    /// Create the account of `wallet` again once it is closed, as anyone may,
    /// and fund its address with one SOL.
    pub fn create_again(&self, wallet: WalletId) {
        let settings = self
            .wallets
            .iter()
            .find(|w| w.id == wallet)
            .and_then(|w| w.kind.vector_settings())
            .unwrap();
        let (scheme, key) = (settings.scheme, settings.key.to_vec());
        self.init_vector(scheme, &key);
    }

    /// Create the account of `key` as the Wallets screen does, through the
    /// app's flow, and fund the wallet's address, its system PDA, with one
    /// SOL. Gives the account, then the address.
    fn init_vector(&self, scheme: SchemeId, key: &[u8]) -> (Pubkey, Pubkey) {
        let account = address(&PROGRAM_ID, scheme, key).unwrap();
        let address = wallet_core::vector::system_pda(&account);
        // One transaction for most schemes; each of a MAYO-2 account's six
        // read from the chain as the one before left it.
        while let Some(step) = run(wallet_flows::vector::initialize_step(
            &self.node,
            self.payer.pubkey(),
            &wallet_core::vector::WalletKeys::new(scheme, key).unwrap(),
            None,
        ))
        .unwrap_or_else(|err| panic!("initialize: {err}"))
        {
            let wire =
                apply_local_signatures(&step.prepared.wire, &[&self.payer as &dyn WalletSigner])
                    .unwrap();
            self.chain()
                .send_wire(&wire)
                .unwrap_or_else(|failure| panic!("initialize: {}", logs(&failure)));
        }
        self.chain().fund(&address, SOL);
        (account, address)
    }

    fn push_vector(
        &mut self,
        label: &str,
        scheme: SchemeId,
        key: Vec<u8>,
        authority: Authority,
    ) -> WalletId {
        let mut wallet = WalletRecord::vector(label, scheme, PROGRAM_ID, key, authority);
        wallet.kind.set_fee_payer(Some(self.wallets[0].id));
        let id = wallet.id;
        self.wallets.push(wallet);
        id
    }

    /// What the site sends, paid by `site_payer`, rebuilt on Sign.
    pub fn rebuild(&self, site_payer: Pubkey, instructions: Vec<Instruction>) -> Adapted {
        let (wire, _) = run(compile_fresh(&self.node, site_payer, instructions)).unwrap();
        self.rebuild_wire(&wire)
    }

    /// Rebuild `wire` as the Sign screen does: an XMSS key this device holds
    /// signs from its own count when that is past the chain's.
    pub fn rebuild_wire(&self, wire: &[u8]) -> Adapted {
        self.rebuild_with(wire, true)
    }

    /// [`Self::rebuild_wire`] by an online device that does not hold the
    /// key: the leaf named is the chain's lowest.
    pub fn rebuild_from_chain(&self, wire: &[u8]) -> Adapted {
        self.rebuild_with(wire, false)
    }

    /// `wrapped`, a transaction rebuilt for its Vector wallets, built again
    /// for leaf `leaf` of `account`, as a key device's `LeafBelowFloor` asked
    /// and as Review and Sign's Build for leaf does.
    pub fn rebuild_for_leaf(
        &self,
        wrapped: &[u8],
        known: &[VectorContext],
        account: &Pubkey,
        leaf: u32,
    ) -> wallet_flows::adapt::ForLeaf {
        let tx = decode_v1_transaction(wrapped).unwrap();
        run(wallet_flows::adapt::rebuild_for_leaf(
            &self.node, &tx, known, account, leaf,
        ))
        .unwrap_or_else(|err| panic!("{err}"))
    }

    fn rebuild_with(&self, wire: &[u8], local: bool) -> Adapted {
        let tx = decode_v1_transaction(wire).unwrap();
        let mut plan = plan_adaptation(&tx, &self.wallets, None)
            .unwrap_or_else(|err| panic!("{err}"))
            .expect("a wallet without a key is asked to sign");
        if local {
            wallet_flows::adapt::raise_local_leaf_floors(
                &mut plan,
                &self.wallets,
                &self.leaf_marks,
            );
        }
        let (adapted, _) = run(wallet_flows::adapt::rebuild(&self.node, &tx, &plan))
            .unwrap_or_else(|err| panic!("{err}"));
        adapted
    }

    /// Sign here, online, as the Sign screen does it: the accounts are read,
    /// what each hash-based key signs with is recorded (leaf marks, then the
    /// vault), then the Vector keys sign; after the screen's simulation, a
    /// second press signs as the payer.
    pub fn sign(&mut self, wire: &[u8], known: &[VectorContext]) -> Result<Signed, String> {
        let known = match decode_v1_transaction(wire) {
            Ok(tx) => run(wallet_flows::vector::read_context(&self.node, &tx, known))
                .unwrap_or_else(|_| known.to_vec()),
            Err(_) => known.to_vec(),
        };
        let vault = self.vault.get_or_insert_with(|| {
            let mut vault = Vault::new(MemoryStore::new());
            vault.create("desk").unwrap();
            vault
        });
        put_in(vault, &self.wallets, &self.seeds);
        let keys = keys_to_sign_with(
            vault,
            &mut self.leaf_marks,
            &self.xmss_retries,
            wire,
            &[&self.payer],
            &known,
            FloorsFrom::Chain,
        )
        .map_err(|err| err.to_string())?;
        (self.wallets, self.seeds) = take_out(vault);
        let mut vector = VectorSigning {
            keys: &keys,
            known: &known,
            cache: Some(&mut self.xmss_retries),
            known_is_current: false,
        };
        super::sign_through(
            Some(&self.node),
            wire,
            &[&self.payer as &dyn WalletSigner],
            &mut vector,
        )
        .map_err(|err| err.to_string())
    }

    /// Sign the move of `wallet`'s XMSS account to its next key as the
    /// device that holds the key does, with no node: from the nonces its own
    /// signatures left.
    pub fn sign_rotation(&mut self, wallet: WalletId) -> wallet_core::protocol::KeyRotation {
        let vault = self.vault.get_or_insert_with(|| {
            let mut vault = Vault::new(MemoryStore::new());
            vault.create("desk").unwrap();
            vault
        });
        put_in(vault, &self.wallets, &self.seeds);
        let rotation =
            wallet_core::vector::sign_rotation(vault, &mut self.leaf_marks, wallet).unwrap();
        (self.wallets, self.seeds) = take_out(vault);
        rotation
    }

    /// [`Self::sign_rotation`], when it may be refused.
    pub fn try_sign_rotation(
        &mut self,
        wallet: WalletId,
    ) -> Result<wallet_core::protocol::KeyRotation, String> {
        let vault = self.vault.get_or_insert_with(|| {
            let mut vault = Vault::new(MemoryStore::new());
            vault.create("desk").unwrap();
            vault
        });
        put_in(vault, &self.wallets, &self.seeds);
        let rotation = wallet_core::vector::sign_rotation(vault, &mut self.leaf_marks, wallet)
            .map_err(|err| err.to_string());
        (self.wallets, self.seeds) = take_out(vault);
        rotation
    }

    /// Rotate key on this device, online: the app reads `wallet`'s account
    /// from the node itself, twice a moment apart
    /// (`read_account_state_steady`), and takes that read as a scanned state
    /// when it knows no better before it signs (`sign_rotation_from_read`).
    /// Nothing is scanned. A restored wallet's second attempt is not signed:
    /// see [`Self::rotate_online_another`].
    pub fn rotate_online(
        &mut self,
        wallet: WalletId,
    ) -> Result<wallet_core::vector::RotationFromRead, String> {
        self.rotate_online_as(wallet, None, |_| {})
    }

    /// [`Self::rotate_online`], and when the person is asked about another
    /// attempt, that attempt confirmed at the state it showed: the app
    /// reads the account again, and signs only at that state.
    pub fn rotate_online_another(
        &mut self,
        wallet: WalletId,
    ) -> Result<wallet_core::vector::RotationFromRead, String> {
        match self.rotate_online(wallet)? {
            wallet_core::vector::RotationFromRead::Another(shown) => {
                self.rotate_online_as(wallet, Some(&shown), |_| {})
            }
            other => Ok(other),
        }
    }

    /// [`Self::rotate_online`], with `between` done to the chain between
    /// its two reads, and `confirmed` the attempt the person confirmed.
    /// Once the account moved and its key has not signed since, the app
    /// reads which signature moved it (`read_move_proof`).
    pub fn rotate_online_as(
        &mut self,
        wallet: WalletId,
        confirmed: Option<&wallet_core::vector::AnotherAttempt>,
        between: impl FnOnce(&mut Chain),
    ) -> Result<wallet_core::vector::RotationFromRead, String> {
        let settings = self
            .wallets
            .iter()
            .find(|w| w.id == wallet)
            .and_then(|w| w.kind.vector_settings())
            .unwrap();
        let (scheme, key) = (settings.scheme, settings.key.to_vec());
        let node = &self.node;
        let read = run(wallet_flows::vector::read_account_state_steady(
            node,
            &wallet_core::vector::WalletKeys::new(scheme, &key).unwrap(),
            async { between(&mut node.chain()) },
        ))
        .map_err(|err| err.to_string())?;
        let proof = self.proof_of(wallet, &read);
        let vault = self.vault.get_or_insert_with(|| {
            let mut vault = Vault::new(MemoryStore::new());
            vault.create("desk").unwrap();
            vault
        });
        put_in(vault, &self.wallets, &self.seeds);
        // Looked for away from the window in the app.
        let found = vault
            .data()
            .unwrap()
            .search_vector_key(&Pubkey::new_from_array(read.account), &read.key);
        let pressed = wallet_core::vector::sign_rotation_from_read(
            vault,
            &mut self.leaf_marks,
            wallet,
            &read,
            found.as_ref(),
            proof.as_ref(),
            confirmed,
        )
        .map_err(|err| err.to_string());
        (self.wallets, self.seeds) = take_out(vault);
        pressed
    }

    /// Send `rotation` as the app sends what Rotate key signed online
    /// (`wallet_flows::vector::rotate`), paid by the desk's hot wallet, and
    /// land it: the move to the next key, then, as the app sends the same
    /// rotation again, the next key's `Initialize` that finishes it
    /// ([`Self::finish_rotation`]). Refused as the app refuses the first.
    pub fn send_rotation(
        &mut self,
        wallet: WalletId,
        rotation: &wallet_core::protocol::KeyRotation,
    ) -> Result<(), String> {
        let keys = self.wallet_keys(wallet);
        self.past_creation(&keys.account);
        let prepared = run(wallet_flows::vector::rotate(
            &self.node,
            self.payer.pubkey(),
            &keys,
            rotation,
        ))
        .map_err(|err| err.to_string())?;
        let paid = self.sign(&prepared.wire, &[])?;
        assert_eq!((paid.authorizations, paid.signatures), (0, 1));
        self.land_rotation(wallet, rotation, &paid.wire);
        Ok(())
    }

    /// Land `wire`, the move of `wallet`'s account to `rotation`'s next key
    /// as `wallet_flows::vector::rotate` built it, past the slot the
    /// account was created in, then the next key's `Initialize`
    /// ([`Self::finish_rotation`]). Answers what the move cost.
    pub fn land_rotation(
        &mut self,
        wallet: WalletId,
        rotation: &wallet_core::protocol::KeyRotation,
        wire: &[u8],
    ) -> Landed {
        let account = self.wallet_keys(wallet).account;
        self.past_creation(&account);
        let landed = self.land(wire);
        self.finish_rotation(wallet, rotation);
        landed
    }

    /// The rotation's move to `rotation`'s next key landed: the account
    /// holds the commitment to it, and nothing signs for it. Send the same
    /// rotation again, as the app does, which gives the next key's
    /// `Initialize`, paid by the desk's hot wallet, and land it.
    pub fn finish_rotation(
        &mut self,
        wallet: WalletId,
        rotation: &wallet_core::protocol::KeyRotation,
    ) -> Landed {
        let keys = self.wallet_keys(wallet);
        let raw = self.chain().account(&keys.account);
        assert_eq!(
            keys.read(raw.as_ref()),
            wallet_core::vector::WalletAccount::Rotating {
                to: wallet_core::vector::commitment(SchemeId::Xmss, &rotation.next_key).unwrap()
            },
            "the move landed, and not the next key's Initialize"
        );
        assert!(run(wallet_flows::vector::rotating_to(
            &self.node,
            &keys,
            &rotation.next_key
        ))
        .unwrap());
        let prepared = run(wallet_flows::vector::rotate(
            &self.node,
            self.payer.pubkey(),
            &keys,
            rotation,
        ))
        .unwrap_or_else(|err| panic!("{err}"));
        let tx = decode_v1_transaction(&prepared.wire).unwrap();
        assert_eq!(tx.signers.len(), 1, "only the fee payer signs");
        let paid = self.sign(&prepared.wire, &[]).unwrap();
        let landed = self.land(&paid.wire);
        let held = VectorAccount::parse(&PROGRAM_ID, &self.chain().account(&keys.account).unwrap())
            .unwrap();
        assert_eq!(held.current_key(), Some(rotation.next_key.as_slice()));
        assert_eq!(held.next_leaf(), Some(0));
        landed
    }

    /// The scheme and key `wallet`'s record names its account by.
    pub fn wallet_keys(&self, wallet: WalletId) -> wallet_core::vector::WalletKeys {
        self.wallets
            .iter()
            .find(|w| w.id == wallet)
            .and_then(|w| w.kind.vector_keys())
            .unwrap()
    }

    /// Move the clock past the slot `account` was created or last moved
    /// in, which the program's `Migrate` refuses (FreshVector).
    pub fn past_creation(&self, account: &Pubkey) {
        const CLOCK: Pubkey = Pubkey::from_str_const("SysvarC1ock11111111111111111111111111111111");
        let mut chain = self.chain();
        // Nothing to wait for where there is no complete account.
        let Some(created) = chain
            .account(account)
            .and_then(|raw| VectorAccount::parse(&PROGRAM_ID, &raw).ok())
            .map(|held| held.created)
        else {
            return;
        };
        let slot = u64::from_le_bytes(chain.data(&CLOCK)[..8].try_into().unwrap());
        if slot <= created {
            chain.warp(created + 1);
        }
    }

    /// How many more times `wallet`, restored from its phrase, can sign its
    /// move to the next key.
    pub fn recovery_left(&mut self, wallet: WalletId) -> Option<u32> {
        let vault = self.vault.get_or_insert_with(|| {
            let mut vault = Vault::new(MemoryStore::new());
            vault.create("desk").unwrap();
            vault
        });
        put_in(vault, &self.wallets, &self.seeds);
        wallet_core::vector::recovery_attempts_left(vault, &self.leaf_marks, wallet)
    }

    /// Install `wallet`'s next key once the chain shows its account holding
    /// it, as the Wallets row does (`take_landed_move`): with the proof the
    /// node shows of the move. Answers what was taken.
    pub fn install_rotation(
        &mut self,
        wallet: WalletId,
        account: &Pubkey,
    ) -> wallet_core::vector::Adopted {
        self.adopt_state_with_proof(wallet, account)
    }

    /// The Wallets row reads `wallet`'s account, sees it moved, and takes
    /// the key it moved to with the proof the node shows of the move
    /// (`take_landed_move`). Answers whether it came in restored.
    pub fn row_takes_the_move(&mut self, wallet: WalletId) -> bool {
        let account = self
            .wallets
            .iter()
            .find(|w| w.id == wallet)
            .and_then(|w| w.vector_account())
            .unwrap();
        self.install_rotation(wallet, &account).restored
    }

    /// Plant the chain's XMSS `next_leaf`. The vault and the leaf marks
    /// are left as they are: signing takes the chain's floor when it is the
    /// highest.
    pub fn set_xmss_leaf(&mut self, account: &Pubkey, leaf: u32) {
        // The identity is the leaf, then the key.
        let start = wallet_core::vector::HEADER_LEN;
        self.chain().patch_data(account, |data| {
            data[start..start + 4].copy_from_slice(&leaf.to_le_bytes());
        });
    }

    /// Prepare a rotating wrap: make the next key for the wallet's scheme and
    /// store it. Returns the next public key.
    pub fn prepare_xmss_rotation(&mut self, wallet: WalletId) -> Vec<u8> {
        let record = self
            .wallets
            .iter_mut()
            .find(|w| w.id == wallet)
            .expect("wallet");
        record.prepare_vector_next_key(&[]).unwrap();
        record.vector_prepared_next_key().unwrap().to_vec()
    }

    /// Add a signature object another device returned, as the Sign screen
    /// does with what it knows of the accounts.
    pub fn accept(&self, wire: &[u8], object: &[u8], known: &[VectorContext]) -> Vec<u8> {
        let QrObject::Signature(signed) = decode_object(object).unwrap() else {
            panic!("a signature object");
        };
        assert!(matches!(signed, SignedObject::AccountAuthorization { .. }));
        let (wire, _) = accept_signature_in(wire, &signed, &AuthContext { vector: known })
            .unwrap_or_else(|err| panic!("{err}"));
        wire
    }

    pub fn land(&self, wire: &[u8]) -> Landed {
        self.chain()
            .send_wire(wire)
            .unwrap_or_else(|failure| panic!("{}", logs(&failure)))
    }
}

/// The key kept in the record of its one account.
pub fn held(key: &KeypairSigner) -> Authority {
    Authority::Held {
        secret: SecretBytes(key.seed_bytes().to_vec()),
        next_leaf: 0,
    }
}

/// What a context note carries of the accounts: no keys, and nothing of
/// what the chain refuses.
pub fn note(context: &[VectorContext]) -> Vec<VectorContext> {
    context
        .iter()
        .map(|known| VectorContext {
            key: None,
            cannot_sign: None,
            ..known.clone()
        })
        .collect()
}

/// Another device, offline, that holds `key` for the account at `address`
/// in a record of its own. It was shown `wire` and the note, and returns the
/// one signature object it made.
pub fn device_signs(wire: &[u8], key: &KeypairSigner, note: &[VectorContext]) -> Vec<u8> {
    let bytes = key.pubkey().to_bytes().to_vec();
    let wallets = [WalletRecord::vector(
        "Mine",
        SchemeId::Ed25519,
        PROGRAM_ID,
        bytes,
        held(key),
    )];
    let keys = local_vector_keys(&wallets);
    let mut vector = VectorSigning {
        keys: &keys,
        known: note,
        cache: None,
        known_is_current: false,
    };
    let signed = run(sign_with(None, wire, &[], &mut vector)).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!((signed.authorizations, signed.signatures), (1, 0));
    let tx = decode_v1_transaction(&signed.wire).unwrap();
    let mut objects = vector_signature_objects(&tx, &AuthContext { vector: note });
    objects.retain(|object| object.pubkey == keys[0].account);
    assert_eq!(objects.len(), 1);
    encode_object(&QrObject::Signature(objects.remove(0).signed)).unwrap()
}

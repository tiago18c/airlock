//! A fee payer refilled by the wallet it pays for (D29), against the real
//! programs: with the tick on, the fee payer's balance after the wallet's
//! transaction lands is what it was before, to the lamport, besides rent it
//! put into accounts the transaction made; with it off, it is the fee less.

use crate::support::node::Node;
use crate::support::vector::{run, Desk as VectorDesk};
use crate::support::{logs, Chain, SOL};
use solana_pubkey::Pubkey;
use std::sync::Mutex;
use wallet_core::adapt::{plan_adaptation, Adapted, AdaptedStep};
use wallet_core::programmatic::create_signer_nonce;
use wallet_core::refill::Refill;
use wallet_core::squads::{Squad, SquadsMember, SquadsProgram, SquadsSetup, PERMISSION_ALL};
use wallet_core::{
    compile_v1, decode_v1_transaction, sign_locally, Instruction, KeypairSigner, WalletId,
    WalletKind, WalletRecord, WalletSigner,
};

fn pay(from: &Pubkey, to: &Pubkey, lamports: u64) -> Instruction {
    solana_system_interface::instruction::transfer(from, to, lamports)
}

/// One device: a hot wallet that pays fees, with its tick as asked, a hot
/// authority key and its programmatic signer, which holds a SOL.
struct App {
    node: Node,
    hot: KeypairSigner,
    hot_id: WalletId,
    authority: KeypairSigner,
    address: Pubkey,
    wallets: Vec<WalletRecord>,
}

impl App {
    fn new(refill: bool) -> Self {
        let mut chain = Chain::new();
        let hot = KeypairSigner::new_random();
        let authority = KeypairSigner::new_random();
        chain.fund(&hot.pubkey(), 10 * SOL);
        let mut hot_wallet = WalletRecord::from_keypair_seed("Fees", hot.seed_bytes());
        hot_wallet.refill_fees = refill;
        let authority_wallet = WalletRecord::from_keypair_seed("Authority", authority.seed_bytes());
        let mut signer =
            WalletRecord::programmatic("Signer", authority.pubkey(), Some(authority_wallet.id));
        let address = signer.address().unwrap();
        signer.kind.set_fee_payer(Some(hot_wallet.id));
        let (nonce, create) = create_signer_nonce(
            &hot.pubkey(),
            &hot.pubkey(),
            "airlock",
            &address,
            chain.nonce_rent(),
        )
        .unwrap();
        chain.send(&[&hot], create.to_vec()).unwrap();
        signer.kind.set_signer_nonce(Some(nonce));
        chain.fund(&address, SOL);
        Self {
            node: Node(Mutex::new(chain)),
            hot_id: hot_wallet.id,
            wallets: vec![hot_wallet, authority_wallet, signer],
            hot,
            authority,
            address,
        }
    }

    fn balance(&self, address: &Pubkey) -> u64 {
        self.node.chain().balance(address)
    }

    /// What a site, or Send, hands over for `from`: it pays and signs.
    fn request(&self, from: &Pubkey, instructions: Vec<Instruction>) -> Vec<u8> {
        let blockhash = self.node.chain().latest_blockhash();
        compile_v1(*from, instructions, None, Some(blockhash))
            .unwrap()
            .wire
    }

    /// Plan, read the chain and rebuild, fitting the limits as the app does.
    fn rebuild(&self, request: &[u8]) -> Adapted {
        let tx = decode_v1_transaction(request).unwrap();
        let plan = plan_adaptation(&tx, &self.wallets, None)
            .unwrap()
            .expect("a wallet without a key is asked to sign");
        let (adapted, _) = run(wallet_flows::adapt::rebuild(&self.node, &tx, &plan))
            .unwrap_or_else(|err| panic!("{err}"));
        adapted
    }

    /// Sign with every key here, the authorization on its own press, and send.
    fn sign_and_send(&self, wire: &[u8], keys: &[&KeypairSigner]) {
        let signers: Vec<&dyn WalletSigner> =
            keys.iter().map(|key| *key as &dyn WalletSigner).collect();
        let mut signed = sign_locally(wire, &signers).unwrap();
        if signed.transaction_next {
            signed = sign_locally(&signed.wire, &signers).unwrap();
        }
        assert!(decode_v1_transaction(&signed.wire).unwrap().fully_signed());
        self.node
            .chain()
            .send_wire(&signed.wire)
            .unwrap_or_else(|failure| panic!("{}", logs(&failure)));
    }

    /// A multisig of `program` with `member` as its one member, acted on by
    /// the authority key's wallet and paid for by the hot wallet. Its vault
    /// holds three SOL.
    fn add_squad(&mut self, program: SquadsProgram) -> Squad {
        let setup = SquadsSetup {
            members: vec![SquadsMember {
                key: self.authority.pubkey(),
                permissions: PERMISSION_ALL,
            }],
            threshold: 1,
            time_lock: 0,
            config_authority: None,
            rent_collector: None,
        };
        let mut chain = self.node.chain();
        let squad = match program {
            SquadsProgram::V4 => {
                let create_key = KeypairSigner::new_random();
                let (squad, create) = Squad::create_v4(
                    &create_key.pubkey(),
                    &self.hot.pubkey(),
                    &chain.treasury,
                    &setup,
                );
                chain.send(&[&self.hot, &create_key], vec![create]).unwrap();
                squad
            }
            SquadsProgram::SmartAccount => {
                let config = chain.data(&program.program_config());
                let count = SquadsProgram::smart_account_count(&config).unwrap();
                let (squad, create) = Squad::create_smart_account(
                    count + 1,
                    &self.hot.pubkey(),
                    &chain.treasury,
                    &setup,
                );
                chain.send(&[&self.hot], vec![create]).unwrap();
                squad
            }
        };
        chain.fund(&squad.vault(0), 3 * SOL);
        drop(chain);
        let mut wallet = WalletRecord::squads("Treasury", squad, Vec::new(), 1);
        if let WalletKind::Squads { member_wallet, .. } = &mut wallet.kind {
            *member_wallet = Some(self.wallets[1].id);
        }
        wallet.kind.set_fee_payer(Some(self.hot_id));
        self.wallets.push(wallet);
        squad
    }
}

#[test]
fn a_programmatic_signer_pays_its_fee_payer_back_to_the_lamport() {
    for refill in [true, false] {
        let app = App::new(refill);
        let recipient = KeypairSigner::new_random().pubkey();
        let request = app.request(&app.address, vec![pay(&app.address, &recipient, SOL / 4)]);
        let adapted = app.rebuild(&request);
        let fee = decode_v1_transaction(&adapted.wire).unwrap().fee_lamports();
        assert_eq!(fee, 5_000);
        let (hot_before, signer_before) =
            (app.balance(&app.hot.pubkey()), app.balance(&app.address));
        app.sign_and_send(&adapted.wire, &[&app.hot, &app.authority]);
        assert_eq!(app.balance(&recipient), SOL / 4);
        if refill {
            assert_eq!(
                adapted.refill,
                Some(Refill::Added {
                    from: app.address,
                    to: app.hot.pubkey(),
                    lamports: fee,
                })
            );
            assert_eq!(app.balance(&app.hot.pubkey()), hot_before);
            assert_eq!(app.balance(&app.address), signer_before - SOL / 4 - fee);
        } else {
            assert_eq!(adapted.refill, None);
            assert_eq!(app.balance(&app.hot.pubkey()), hot_before - fee);
            assert_eq!(app.balance(&app.address), signer_before - SOL / 4);
        }
    }
}

#[test]
fn a_vector_wallet_pays_its_fee_payer_back_to_the_lamport() {
    for refill in [true, false] {
        let mut desk = VectorDesk::new();
        desk.wallets[0].refill_fees = refill;
        let wallet = desk.add_vector("Quantum", true);
        let recipient = KeypairSigner::new_random().pubkey();
        let adapted = desk.rebuild(
            wallet.address,
            vec![pay(&wallet.address, &recipient, SOL / 4)],
        );
        let payer = desk.payer.pubkey();
        let (payer_before, wallet_before) = {
            let chain = desk.chain();
            (chain.balance(&payer), chain.balance(&wallet.address))
        };
        let signed = desk.sign(&adapted.wire, &adapted.context).unwrap();
        let fee = decode_v1_transaction(&signed.wire).unwrap().fee_lamports();
        desk.land(&signed.wire);
        let chain = desk.chain();
        assert_eq!(chain.balance(&recipient), SOL / 4);
        if refill {
            assert_eq!(
                adapted.refill,
                Some(Refill::Added {
                    from: wallet.address,
                    to: payer,
                    lamports: fee,
                })
            );
            assert_eq!(chain.balance(&payer), payer_before);
            assert_eq!(
                chain.balance(&wallet.address),
                wallet_before - SOL / 4 - fee
            );
        } else {
            assert_eq!(adapted.refill, None);
            assert_eq!(chain.balance(&payer), payer_before - fee);
        }
    }
}

#[test]
fn a_vault_pays_its_fee_payer_back_the_fee_and_not_the_rent() {
    for program in [SquadsProgram::V4, SquadsProgram::SmartAccount] {
        let mut app = App::new(true);
        let squad = app.add_squad(program);
        let vault = squad.vault(0);
        let recipient = KeypairSigner::new_random().pubkey();
        let request = app.request(&vault, vec![pay(&vault, &recipient, SOL)]);
        let adapted = app.rebuild(&request);
        let fee = decode_v1_transaction(&adapted.wire).unwrap().fee_lamports();
        // Paid by the hot wallet, signed by the member: two signatures.
        assert_eq!(fee, 10_000, "{program:?}");
        assert_eq!(
            adapted.refill,
            Some(Refill::Added {
                from: vault,
                to: app.hot.pubkey(),
                lamports: fee,
            }),
            "{program:?}"
        );
        let executes = adapted.steps.iter().any(|step| match step {
            AdaptedStep::SquadsSync { .. } => true,
            AdaptedStep::Squads { executor, .. } => executor.is_some(),
            AdaptedStep::Programmatic { .. } | AdaptedStep::Vector { .. } => false,
        });
        assert!(executes, "{program:?}");
        let (hot_before, vault_before) = (app.balance(&app.hot.pubkey()), app.balance(&vault));
        app.sign_and_send(&adapted.wire, &[&app.hot, &app.authority]);
        assert_eq!(app.balance(&recipient), SOL, "{program:?}");
        assert_eq!(app.balance(&vault), vault_before - SOL - fee, "{program:?}");
        // A v4 proposal keeps its transaction and proposal accounts, whose
        // rent the fee payer put in; a smart account's run at once keeps
        // nothing. The fee itself comes back.
        let rent: u64 = match program {
            SquadsProgram::V4 => [squad.transaction(1), squad.proposal(1)]
                .iter()
                .map(|account| app.balance(account))
                .sum(),
            SquadsProgram::SmartAccount => 0,
        };
        assert_eq!(
            app.balance(&app.hot.pubkey()),
            hot_before - rent,
            "{program:?}"
        );
    }
}

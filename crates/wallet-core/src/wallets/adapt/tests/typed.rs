//! Rebuilding for a wallet whose fee payer is a typed signer (SIMD-0759):
//! the transaction that reaches the chain is a v2 one, and both signatures
//! of one ML-DSA-44 key in it are valid.

use super::vector::vector_account;
use super::*;
use crate::keys::derive::Bip39Seed;
use crate::review::signing::sign_locally_in;
use crate::tx::decode::TxFormat;
use crate::wallets::relay::{authority_slots_in, AuthContext};
use crate::wallets::seeds::SeedKind;
use crate::wallets::vault::VaultData;
use crate::wallets::vector::{
    advance_message, local_vector_keys, read_advance, stored_identity, verify, SchemeId, PROGRAM_ID,
};
use solana_message::v2::{MAX_TRANSACTION_SIZE, V2_PREFIX};
use solana_message::VersionedMessage;
use solana_transaction::versioned::VersionedTransaction;
use solana_typed_signature::SignatureScheme;

const PHRASE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";

const TYPED: SeedKind = SeedKind::TypedSigner {
    scheme: SchemeId::MlDsa44,
};

/// A vault with the account of the test phrase, the typed signer wallet of
/// its ML-DSA-44 key, and the wallet of `kind` paid for by it: the vault,
/// the typed signer's id and the other wallet's.
fn paid_by_typed(kind: SeedKind) -> (VaultData, WalletId, WalletId) {
    let mut data = VaultData::default();
    let seed = Bip39Seed::from_phrase(PHRASE, "").unwrap();
    let account = data.add_seed("Treasury", &seed, true).unwrap();
    let typed = data.open_kind(account, 0, TYPED, "Quantum").unwrap()[0];
    let other = *data
        .open_kind(account, 0, kind, "Acting")
        .unwrap()
        .last()
        .unwrap();
    data.wallets
        .iter_mut()
        .find(|wallet| wallet.id == other)
        .unwrap()
        .kind
        .set_fee_payer(Some(typed));
    (data, typed, other)
}

fn wallet(data: &VaultData, id: WalletId) -> &WalletRecord {
    data.wallets.iter().find(|wallet| wallet.id == id).unwrap()
}

#[test]
fn a_vector_ml_dsa_44_send_paid_by_the_keys_typed_signer_is_v2_fits_and_signs_twice() {
    let (data, typed, vector) = paid_by_typed(SeedKind::Vector {
        scheme: SchemeId::MlDsa44,
    });
    let payer = wallet(&data, typed).address().unwrap();
    let acting = wallet(&data, vector);
    let (address, account) = (acting.address().unwrap(), acting.vector_account().unwrap());
    let key = acting.kind.vector_settings().unwrap().key.to_vec();
    // No Ed25519 key anywhere: the account has no Key wallet.
    assert!(data
        .wallets
        .iter()
        .all(|wallet| !wallet.kind.signs_ed25519()));

    // What Send builds: the Vector wallet sends, and names its fee payer.
    let site = site_tx(address);
    let plan = plan_adaptation(&site, &data.wallets, None)
        .unwrap()
        .unwrap();
    assert_eq!(plan.fee_payer, payer);
    let nonce = [6u8; 32];
    let read = [
        (account, vector_account(&key, SchemeId::MlDsa44, nonce)),
        clock(),
    ];
    let adapted = plan.build(&site, &read, blockhash(2)).unwrap();
    assert_eq!(adapted.fee_payer, payer);

    // A v2 transaction: one typed entry, the payer's, and it fits.
    let tx = decode_v1_like_transaction(&adapted.wire).unwrap();
    assert_eq!(tx.format, TxFormat::V2);
    assert_eq!(adapted.wire[0], V2_PREFIX);
    assert_eq!(signer_keys(&tx), vec![payer]);
    assert_eq!(tx.signer_schemes(), vec![SignatureScheme::MlDsa44]);
    assert!(is_plain_account(&tx, &address));
    // The message, the payer's 3,734-byte entry, and in the message the
    // Verify's 2,420-byte signature.
    let entry = SignatureScheme::MlDsa44.prefixed_len();
    assert_eq!(adapted.wire.len(), tx.message.len() + entry);
    assert!(tx.message.len() > SchemeId::MlDsa44.signature_len());
    assert!(adapted.wire.len() <= MAX_TRANSACTION_SIZE);
    // A transfer of five lamports: 6,542 bytes, 1,650 left.
    assert_eq!((adapted.wire.len(), tx.message.len()), (6_542, 2_808));
    assert_eq!(MAX_TRANSACTION_SIZE - adapted.wire.len(), 1_650);
    assert_eq!(tx.size_limit(), MAX_TRANSACTION_SIZE);
    assert!(!tx.too_large());

    // Signing: the key signs the advance's message in its Verify first,
    // and on the next press the transaction itself, as its typed signer.
    let typed_key = wallet(&data, typed).typed_signer_key().unwrap();
    let signers: [&dyn WalletSigner; 1] = [&typed_key];
    let held = local_vector_keys(&data.wallets);
    assert_eq!(held.len(), 1);
    let ctx = AuthContext {
        vector: &adapted.context,
    };
    let first = sign_locally_in(&adapted.wire, &signers, &held, &ctx).unwrap();
    assert_eq!((first.authorizations, first.signatures), (1, 0));
    assert!(first.transaction_next);
    let second = sign_locally_in(&first.wire, &signers, &held, &ctx).unwrap();
    assert_eq!((second.authorizations, second.signatures), (0, 1));
    // Signing changes no length.
    assert_eq!(second.wire.len(), adapted.wire.len());

    // The transaction entry is a valid ML-DSA-44 signature of the message,
    // by the proposal's rules, as the SDK checks them.
    let signed: VersionedTransaction = wincode::deserialize_exact(&second.wire).unwrap();
    assert!(matches!(signed.message, VersionedMessage::V2(_)));
    assert!(signed.verify_and_hash_message().is_ok());
    assert_eq!(&signed.message.static_account_keys()[..1], &[payer]);
    // And the Verify holds a valid signature of the same key over the
    // advance's message, as the verifier program checks it.
    let tx = decode_v1_like_transaction(&second.wire).unwrap();
    let slot = authority_slots_in(&tx, &ctx)[0];
    assert_eq!((slot.signed, slot.verified), (true, Some(true)));
    let native = tx.native_instructions();
    let read = read_advance(&native).unwrap();
    let message = advance_message(&native, &payer, &[nonce]).unwrap();
    assert_eq!(read.named_message, message);
    verify(
        SchemeId::MlDsa44,
        &stored_identity(SchemeId::MlDsa44, &key).unwrap(),
        &message,
        &[],
        &read.signers[0].signature,
    )
    .unwrap();
    // The two signatures are of the one key, over different bytes.
    assert_ne!(
        read.signers[0].signature.as_slice(),
        signed.signatures.first().unwrap().signature()
    );
    assert_eq!(tx.id(), Some(crate::ids::TxId::of_v2_message(&tx.message)));
}

#[test]
fn a_programmatic_signer_paid_by_a_typed_signer_is_rebuilt_as_v2() {
    let (mut data, typed, signer) = paid_by_typed(SeedKind::Signer);
    let payer = wallet(&data, typed).address().unwrap();
    let nonce_account = pk(90);
    data.wallets
        .iter_mut()
        .find(|wallet| wallet.id == signer)
        .unwrap()
        .kind
        .set_signer_nonce(Some(nonce_account));
    let address = wallet(&data, signer).address().unwrap();
    let site = site_tx(address);
    let plan = plan_adaptation(&site, &data.wallets, None)
        .unwrap()
        .unwrap();
    assert_eq!(plan.fee_payer, payer);
    let mut nonce = vec![0u8; SIGNER_NONCE_LEN];
    nonce[..32].copy_from_slice(blockhash(7).as_ref());
    nonce[32..64].copy_from_slice(address.as_ref());
    let read = [(nonce_account, owned(ED25519_SIGNER_PROGRAM_ID, nonce))];
    let adapted = plan.build(&site, &read, blockhash(2)).unwrap();
    let tx = decode_v1_like_transaction(&adapted.wire).unwrap();
    assert_eq!(tx.format, TxFormat::V2);
    assert_eq!(signer_keys(&tx), vec![payer]);
    assert!(adapted.wire.len() <= MAX_TRANSACTION_SIZE);
}

#[test]
fn with_an_ed25519_payer_the_rebuild_is_the_v1_transaction_it_always_was() {
    // The same vault with a typed signer in it changes nothing for a wallet
    // an Ed25519 key pays for.
    let mut d = desk();
    let key = KeypairSigner::new_random();
    let (_, address, account) = super::vector::add_vector(&mut d, &key);
    let site = site_tx(address);
    let read = [
        (
            account,
            vector_account(&key.pubkey().to_bytes(), SchemeId::Ed25519, [6; 32]),
        ),
        clock(),
    ];
    let build = |wallets: &[WalletRecord]| {
        plan_adaptation(&site, wallets, None)
            .unwrap()
            .unwrap()
            .build(&site, &read, blockhash(2))
            .unwrap()
            .wire
    };
    let before = build(&d.wallets);
    let (data, _, _) = paid_by_typed(SeedKind::Key);
    d.wallets.extend(data.wallets);
    let after = build(&d.wallets);
    assert_eq!(after, before);
    assert_eq!(
        decode_v1_like_transaction(&after).unwrap().format,
        TxFormat::V1
    );
    assert_eq!(PROGRAM_ID, crate::wallets::vector::PROGRAM_ID);
}

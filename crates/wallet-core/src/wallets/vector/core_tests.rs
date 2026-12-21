//! What `wallets/vector` writes out by hand, held to the program's client
//! crates: `vector-signer`, `vector-interface` and each scheme's SDK, at the
//! revisions our forks pin, under our program and verifier IDs.

use super::*;
use crate::fixtures::pk;
use crate::ids::SYSTEM_PROGRAM_ID;
use crate::keys::{KeypairSigner, WalletSigner};
use solana_instruction::Instruction;

#[test]
fn the_program_and_verifiers_are_our_deployment() {
    assert_eq!(
        PROGRAM_ID.to_string(),
        "CWSpjDVMTpnnxadpt99jxDML7zKN2CNP4fKpBNt4Rbug"
    );
    let deployed = [
        (
            SchemeId::Ed25519,
            "24NFe1yqfouGJXoA9U5AwwCtDbfh5gpm71JfBVzsnibN",
        ),
        (
            SchemeId::Falcon512,
            "9XQgDaPMvn4CES2eRPKBggufz9jX5UARYwCoB87dHDzH",
        ),
        (
            SchemeId::MlDsa44,
            "CV6eQx6vqekX8jtnojtiXKWDQJ6iCu5iFLeCpkQTzKG3",
        ),
        (
            SchemeId::Xmss,
            "GhbFsGz7iUPY6zNfYFsJbhvwF2gNns5Un8PNv2KRGwav",
        ),
        (
            SchemeId::Mayo2,
            "D6xQFYG6NXYwh5C3J7HfoQrezBbfe867PZivQHgPmGgW",
        ),
    ];
    assert_eq!(deployed.len(), SchemeId::ALL.len());
    for (scheme, verifier) in deployed {
        assert_eq!(scheme.verifier().to_string(), verifier, "{scheme:?}");
        assert_eq!(SchemeId::from_verifier(&scheme.verifier()), Some(scheme));
    }
    // The program, and the Winternitz verifier the app dropped, are none of
    // its schemes.
    let winternitz = Pubkey::from_str_const("4eXpvxRmPvGYrnMaLTvtr5jX4YNNTeqgMGqjwtBqwZvc");
    for dropped in [winternitz, PROGRAM_ID] {
        assert_eq!(SchemeId::from_verifier(&dropped), None);
    }
}

#[test]
fn the_layout_is_the_crates() {
    assert_eq!(HEADER_LEN, vector_signer::VectorAccount::HEADER_LEN);
    assert_eq!(HEADER_LEN, vector_interface::IDENTITY);
    assert_eq!(VECTOR_SEED, vector_signer::VECTOR_SEED);
    assert_eq!(
        PASSTHROUGH_DISCRIMINATOR,
        vector_signer::VectorInstruction::Passthrough as u8
    );
    assert_eq!(
        INITIALIZE_DISCRIMINATOR,
        vector_signer::VectorInstruction::Initialize as u8
    );
    assert_eq!(ADVANCE_DISCRIMINATOR, 0);
    assert_eq!(CLOSE_DISCRIMINATOR, 4);
    assert_eq!(MAX_PASSTHROUGH_SIGNERS, 16);
    assert_eq!(
        signed_message(&[3; 32]),
        vector_signer::signed(&[3; 32]),
        "what a key signs"
    );
    // An advance that never expires carries the slot the program reads as
    // none.
    let built = advance(
        &PENDING_MESSAGE,
        NEVER_EXPIRES,
        &[AdvanceEntry {
            scheme: SchemeId::Ed25519,
            account: crate::wallets::vector::address(
                &crate::wallets::vector::PROGRAM_ID,
                SchemeId::Ed25519,
                &[7; 32],
            )
            .unwrap(),
            update: &[],
            signature: &[0; 64],
        }],
    )
    .unwrap();
    assert_eq!(advance_valid_until(&built[1].data), Some(NEVER_EXPIRES));
}

#[test]
fn every_scheme_has_the_lengths_of_its_sdk() {
    let sdk = [
        (
            SchemeId::Ed25519,
            vector_ed25519::IDENTITY_LEN,
            vector_ed25519::IDENTITY_LEN,
            vector_ed25519::SIGNATURE_LEN,
        ),
        (
            SchemeId::Falcon512,
            vector_falcon512::PUBLIC_KEY_LEN,
            vector_falcon512::IDENTITY_LEN,
            vector_falcon512::SIGNATURE_LEN,
        ),
        (
            SchemeId::MlDsa44,
            vector_mldsa44::PUBLIC_KEY_LEN,
            vector_mldsa44::IDENTITY_LEN,
            vector_mldsa44::SIGNATURE_LEN,
        ),
        (
            SchemeId::Xmss,
            vector_xmss::PUBLIC_KEY_LEN,
            vector_xmss::identity(&[0; vector_xmss::PUBLIC_KEY_LEN], 0).len(),
            vector_xmss::SIGNATURE_LEN,
        ),
    ];
    for (scheme, key, identity, signature) in sdk {
        assert_eq!(scheme.key_len(), key, "{scheme:?}");
        assert_eq!(scheme.identity_len(), identity, "{scheme:?}");
        assert_eq!(scheme.signature_len(), signature, "{scheme:?}");
    }
}

/// What the SDK's `Account` of `key` under `scheme` says: its address, its
/// system address, its `Initialize`s paid by `payer`, and its approval at
/// `nonce` (at `leaf`, for an XMSS key).
pub(crate) struct Sdk {
    pub address: Pubkey,
    pub system_address: Pubkey,
    pub initialize: Vec<Instruction>,
    pub approval: vector_signer::Approval,
}

/// `$body` with `$k` the SDK's key of `$key` under `$scheme`, and `$update`
/// its update at `$leaf`.
macro_rules! with_sdk_key {
    ($scheme:expr, $key:expr, $leaf:expr, |$k:ident, $update:ident| $body:expr) => {{
        let key: &[u8] = $key;
        match $scheme {
            SchemeId::Ed25519 => {
                let $k = vector_ed25519::Ed25519::new(key.try_into().unwrap());
                let $update = ();
                $body
            }
            SchemeId::Falcon512 => {
                let $k = vector_falcon512::Falcon512::try_from(
                    <&[u8; vector_falcon512::PUBLIC_KEY_LEN]>::try_from(key).unwrap(),
                )
                .unwrap();
                let $update = ();
                $body
            }
            SchemeId::MlDsa44 => {
                let $k = vector_mldsa44::MlDsa44::new(key.try_into().unwrap());
                let $update = ();
                $body
            }
            SchemeId::Xmss => {
                let $k = vector_xmss::Xmss::new(key.try_into().unwrap());
                let $update = vector_xmss::Leaf($leaf);
                $body
            }
            SchemeId::Mayo2 => {
                let $k = vector_mayo2::Mayo2::new(key.try_into().unwrap());
                let $update = ();
                $body
            }
        }
    }};
}

/// The SDK's key `K`, whose signatures are taken as they come: these tests
/// finish what `prepare` builds with signatures of zeros, which a key's own
/// `encode` refuses (Falcon-512 reads one as compressed, XMSS its leaf).
struct Unchecked<K>(K);

impl<K: vector_signer::Key> vector_signer::Key for Unchecked<K> {
    type Update = K::Update;

    fn verifier(&self) -> Pubkey {
        self.0.verifier()
    }

    fn identity(&self) -> Vec<u8> {
        self.0.identity()
    }

    fn identity_len(&self) -> usize {
        self.0.identity_len()
    }

    fn state_len(&self) -> u16 {
        self.0.state_len()
    }

    fn update(&self, update: &K::Update) -> Result<Vec<u8>, vector_signer::SignError> {
        self.0.update(update)
    }

    fn updates(
        &self,
        update: &K::Update,
        bytes: &[u8],
    ) -> Result<Vec<(u16, Vec<u8>)>, vector_signer::SignError> {
        self.0.updates(update, bytes)
    }

    fn signature_len(&self) -> usize {
        self.0.signature_len()
    }

    fn message(&self, digest: &[u8; 32]) -> Vec<u8> {
        self.0.message(digest)
    }
}

pub(crate) fn sdk_account(
    scheme: SchemeId,
    key: &[u8],
    payer: &Pubkey,
    nonce: [u8; 32],
    leaf: u32,
) -> Sdk {
    with_sdk_key!(scheme, key, leaf, |k, update| {
        let account = vector_signer::Account::new(Unchecked(k));
        Sdk {
            address: account.address(),
            system_address: account.system_address(),
            initialize: account.initialize(payer).unwrap(),
            approval: account.at(nonce, update),
        }
    })
}

/// What the SDK's `Account::migrate` of `account` to `key` under `scheme`
/// builds: the `Migrate`, then `key`'s `Initialize`s at `account`.
fn sdk_migrate(account: Pubkey, scheme: SchemeId, key: &[u8], payer: &Pubkey) -> Vec<Instruction> {
    with_sdk_key!(scheme, key, 0, |k, _update| {
        vector_signer::Account::from_address(account, k.clone())
            .migrate(payer, &k)
            .unwrap()
    })
}

fn key_of(scheme: SchemeId, falcon: &[u8]) -> Vec<u8> {
    match scheme {
        SchemeId::Falcon512 => falcon.to_vec(),
        SchemeId::Ed25519 => KeypairSigner::from_seed(&[7; 32])
            .unwrap()
            .pubkey()
            .to_bytes()
            .to_vec(),
        SchemeId::MlDsa44 | SchemeId::Xmss | SchemeId::Mayo2 => vec![7; scheme.key_len()],
    }
}

#[test]
fn every_address_is_the_one_the_sdk_signer_has() {
    let (falcon, _) = new_falcon512_authority();
    for scheme in SchemeId::ALL {
        let key = key_of(scheme, &falcon);
        let initial = initial_key(scheme, &key).unwrap();
        assert_eq!(initial.len(), scheme.initial_key_len(), "{scheme:?}");
        let signer = sdk_account(scheme, &key, &pk(1), [1; 32], 0);
        let account = address(&PROGRAM_ID, scheme, &key).unwrap();
        assert_eq!(account, signer.address, "{scheme:?}");
        assert_eq!(
            account,
            vector_signer::find_vector_pda(&scheme.verifier(), &initial).0
        );
        assert_eq!(system_pda(&account), signer.system_address, "{scheme:?}");
        assert_eq!(
            wallet_address(&PROGRAM_ID, scheme, &key).unwrap(),
            signer.system_address
        );
    }
}

#[test]
fn the_initializes_are_the_sdks_in_count_and_bytes() {
    let (falcon, _) = new_falcon512_authority();
    let payer = pk(1);
    let counts: Vec<usize> = SchemeId::ALL
        .iter()
        .map(|scheme| scheme.initialize_count())
        .collect();
    assert_eq!(counts, [1, 1, 3, 1, 12]);
    for scheme in SchemeId::ALL {
        let key = key_of(scheme, &falcon);
        let ours = initialize(&payer, scheme, &key).unwrap();
        let theirs = sdk_account(scheme, &key, &payer, [1; 32], 0).initialize;
        assert_eq!(theirs.len(), scheme.initialize_count(), "{scheme:?}");
        assert_eq!(
            ours.iter().map(Vec::len).collect::<Vec<_>>(),
            scheme.initialize_transactions(None),
            "{scheme:?}"
        );
        assert_eq!(
            scheme.initialize_transactions(None).iter().sum::<usize>(),
            scheme.initialize_count()
        );
        assert_eq!(ours.concat(), theirs, "{scheme:?}");
        assert_eq!(theirs[0].accounts[2].pubkey, SYSTEM_PROGRAM_ID);
    }
}

#[test]
fn a_migrate_and_the_initializes_after_it_are_the_sdks() {
    let (falcon, _) = new_falcon512_authority();
    let payer = pk(1);
    // An account some other key created.
    let account = address(&PROGRAM_ID, SchemeId::Ed25519, &[9; 32]).unwrap();
    for scheme in SchemeId::ALL {
        let key = key_of(scheme, &falcon);
        let ours = migrate(&account, scheme, &key).unwrap();
        // The client crate's names the fee payer as the `Migrate`'s payer;
        // this app names the account itself, which signs already.
        let theirs = sdk_migrate(account, scheme, &key, &account);
        assert_eq!(ours, theirs[0], "{scheme:?}");
        assert_eq!(ours.accounts[2].pubkey, account);
        let initializes = initialize_at(
            &payer,
            &account,
            scheme,
            &key,
            None,
            scheme.initializes_per_transaction(),
        )
        .unwrap()
        .concat();
        assert_eq!(
            initializes,
            sdk_migrate(account, scheme, &key, &payer)[1..],
            "{scheme:?}"
        );
    }
}

/// `Migrate` grows an identity under 32 bytes to hold the commitment, and
/// its payer tops up the rent: none of the app's is, so the account it
/// names as payer, itself, never pays.
#[test]
fn no_identity_grows_to_hold_a_commitment() {
    for scheme in SchemeId::ALL {
        assert!(scheme.initial_key_len() >= 32, "{scheme:?}");
        assert!(scheme.identity_len() >= 32, "{scheme:?}");
    }
}

#[test]
fn an_ml_dsa_identity_is_its_key_and_what_the_verifier_expands_it_to() {
    let key = vec![7; SchemeId::MlDsa44.key_len()];
    let identity = stored_identity(SchemeId::MlDsa44, &key).unwrap();
    assert_eq!(identity.len(), vector_mldsa44::IDENTITY_LEN);
    assert_eq!(&identity[..key.len()], key.as_slice());
    // Every other scheme stores what it is created with.
    let (falcon, _) = new_falcon512_authority();
    for scheme in [SchemeId::Ed25519, SchemeId::Falcon512, SchemeId::Xmss] {
        let key = key_of(scheme, &falcon);
        assert_eq!(
            stored_identity(scheme, &key).unwrap(),
            initial_key(scheme, &key).unwrap()
        );
    }
}

/// One signer of an advance: its scheme, its key, the nonce it signs over
/// and the leaf it signs at (XMSS only).
type Signer = (SchemeId, Vec<u8>, [u8; 32], u32);

/// What the client crate's `prepare` builds for `signers`, running `inner`
/// as their accounts and paid by `fee_payer`: the instructions with zero
/// signatures, and the digest.
fn prepared_by_the_sdk(
    signers: &[Signer],
    fee_payer: &Pubkey,
    inner: &[Instruction],
    valid_until: Option<u64>,
) -> (Vec<Instruction>, [u8; 32]) {
    let approvals: Vec<_> = signers
        .iter()
        .map(|(scheme, key, nonce, leaf)| {
            sdk_account(*scheme, key, fee_payer, *nonce, *leaf).approval
        })
        .collect();
    let prepared = vector_signer::prepare(
        &approvals,
        fee_payer,
        inner,
        &vector_signer::Options {
            before: &[],
            after: &[],
            valid_until: valid_until.unwrap_or(u64::MAX),
        },
    )
    .unwrap();
    let digest = prepared.digest;
    let instructions = zero_signed(prepared, signers.iter().map(|(scheme, ..)| *scheme));
    (instructions, digest)
}

/// `prepared` finished with signatures of zeros, of keys of
/// [`sdk_account`]'s.
pub(crate) fn zero_signed(
    prepared: vector_signer::Prepared,
    schemes: impl IntoIterator<Item = SchemeId>,
) -> Vec<Instruction> {
    let zeros: Vec<Vec<u8>> = schemes
        .into_iter()
        .map(|scheme| vec![0; scheme.signature_len()])
        .collect();
    prepared.finish(&zeros).unwrap()
}

#[test]
fn an_advance_and_its_passthrough_are_the_sdks_and_so_is_their_message() {
    let (falcon, _) = new_falcon512_authority();
    let fee_payer = pk(40);
    // All five do not fit one transaction: ML-DSA-44's signature alone is
    // 2,420 bytes.
    for group in [
        [SchemeId::Ed25519, SchemeId::MlDsa44, SchemeId::Mayo2],
        [SchemeId::Falcon512, SchemeId::Xmss, SchemeId::Mayo2],
    ] {
        let signers: Vec<Signer> = group
            .iter()
            .enumerate()
            .map(|(at, &scheme)| {
                let key = key_of(scheme, &falcon);
                (scheme, key, [at as u8 + 1; 32], 3)
            })
            .collect();
        // Each wallet sends a lamport from its address.
        let inner: Vec<Instruction> = signers
            .iter()
            .map(|(scheme, key, ..)| {
                let from = wallet_address(&PROGRAM_ID, *scheme, key).unwrap();
                solana_system_interface::instruction::transfer(&from, &pk(41), 1)
            })
            .collect();
        for valid_until in [Some(77), None] {
            let (theirs, message) = prepared_by_the_sdk(&signers, &fee_payer, &inner, valid_until);
            let zeros: Vec<Vec<u8>> = signers
                .iter()
                .map(|(scheme, ..)| vec![0; scheme.signature_len()])
                .collect();
            let updates: Vec<Vec<u8>> = signers
                .iter()
                .map(|(scheme, _, _, leaf)| {
                    if scheme.is_stateful() {
                        crate::wallets::relay::xmss_keep(*leaf).unwrap()
                    } else {
                        vec![]
                    }
                })
                .collect();
            let entries: Vec<AdvanceEntry> = signers
                .iter()
                .zip(&zeros)
                .zip(&updates)
                .map(|(((scheme, key, ..), signature), update)| AdvanceEntry {
                    scheme: *scheme,
                    account: address(&PROGRAM_ID, *scheme, key).unwrap(),
                    update,
                    signature,
                })
                .collect();
            let mut ours =
                advance(&message, valid_until.unwrap_or(NEVER_EXPIRES), &entries).unwrap();
            let accounts: Vec<Pubkey> = signers
                .iter()
                .map(|(scheme, key, ..)| address(&PROGRAM_ID, *scheme, key).unwrap())
                .collect();
            ours.push(multi_passthrough(&accounts, &inner).unwrap());
            assert_eq!(ours, theirs);
            let nonces: Vec<[u8; 32]> = signers.iter().map(|(_, _, nonce, _)| *nonce).collect();
            assert_eq!(
                advance_message(&ours, &fee_payer, &nonces).unwrap(),
                message
            );
        }
    }
}

#[test]
fn a_close_and_a_withdraw_are_the_sdks_run_as_the_account() {
    let key = key_of(SchemeId::Ed25519, &[]);
    let account = address(&PROGRAM_ID, SchemeId::Ed25519, &key).unwrap();
    let receiver = pk(5);
    assert_eq!(
        withdraw(SchemeId::Ed25519, &key, &receiver, 9).unwrap(),
        vector_signer::create_withdraw_instruction(&account, &receiver, 9)
    );
    let close_it = close(&account, &receiver);
    assert_eq!(
        close_it,
        vector_signer::create_close_instruction(&account, &receiver)
    );
    // Run as the account, as the client crate runs it.
    let nonce = [3; 32];
    let signers = [(SchemeId::Ed25519, key.clone(), nonce, 0)];
    let (theirs, message) =
        prepared_by_the_sdk(&signers, &pk(6), std::slice::from_ref(&close_it), None);
    let mut ours = advance(
        &message,
        NEVER_EXPIRES,
        &[AdvanceEntry {
            scheme: SchemeId::Ed25519,
            account: crate::wallets::vector::address(
                &crate::wallets::vector::PROGRAM_ID,
                SchemeId::Ed25519,
                &key,
            )
            .unwrap(),
            update: &[],
            signature: &[0; 64],
        }],
    )
    .unwrap();
    ours.push(account_passthrough(account, &[close_it]).unwrap());
    assert_eq!(ours, theirs);
}

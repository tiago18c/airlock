//! Which keys one press of Sign uses, and what it records for them: only an
//! account that signs the transaction now records a leaf, and an XMSS key
//! that keeps itself signs with exactly the leaf the transaction names.

use super::leaves_tests::Device;
use super::{keys_to_sign_with, local_leaf_floor, FloorsFrom, LeafError};
use crate::fixtures::{blockhash, compile, pk, transfer};
use crate::tx::decode::decode_v1_transaction;
use crate::wallets::relay::{
    sign_vector_authorizations, wrap_close, wrap_for_vector, xmss_keep, AuthContext, VectorContext,
    VectorWrap,
};
use crate::wallets::vector::{
    system_pda, xmss_from_seed, xmss_next_key, SchemeId, VectorKey, XmssRetryCache, XMSS_LEAVES,
};

/// The nonce the device's account is at.
const NONCE: [u8; 32] = [3; 32];

trait Press {
    fn keys_for(&mut self, wire: &[u8], known: &[VectorContext]) -> Vec<VectorKey>;
    fn press(
        &mut self,
        wire: &[u8],
        known: &[VectorContext],
        floors: FloorsFrom,
    ) -> Result<Vec<VectorKey>, LeafError>;
    fn wrapped_transfer(&self) -> (Vec<u8>, Vec<VectorContext>);
    fn wrapped_at(&self, floor: u32) -> (Vec<u8>, Vec<VectorContext>);
}

impl Press for Device {
    /// The keys one press of Sign would use for `wire`.
    fn keys_for(&mut self, wire: &[u8], known: &[VectorContext]) -> Vec<VectorKey> {
        self.press(wire, known, FloorsFrom::Chain).unwrap()
    }

    fn press(
        &mut self,
        wire: &[u8],
        known: &[VectorContext],
        floors: FloorsFrom,
    ) -> Result<Vec<VectorKey>, LeafError> {
        keys_to_sign_with(
            &mut self.vault,
            &mut self.marks,
            &XmssRetryCache::default(),
            wire,
            &[],
            known,
            floors,
        )
    }

    /// A transfer out of this device's account, wrapped for it at leaf 0,
    /// and what signing it needs to know of the account.
    fn wrapped_transfer(&self) -> (Vec<u8>, Vec<VectorContext>) {
        self.wrapped_at(0)
    }

    /// The same, wrapped to sign with leaf `floor`.
    fn wrapped_at(&self, floor: u32) -> (Vec<u8>, Vec<VectorContext>) {
        let site = compile(pk(1), vec![transfer(system_pda(&self.account), pk(5), 1)]).wire;
        let current = device_key();
        // The Verify names the key the account holds at the leaf after
        // `floor`, which keeps it and has it sign with `floor`.
        let wrap = VectorWrap {
            account: self.account,
            scheme: SchemeId::Xmss,
            key: vec![7; SchemeId::Xmss.key_len()],
            nonce: NONCE,
            next_key: Some(xmss_keep(&current, floor).unwrap()),
        };
        let wire = wrap_for_vector(
            &decode_v1_transaction(&site).unwrap(),
            &[wrap],
            pk(1),
            blockhash(2),
            1_000,
        )
        .unwrap();
        let known = vec![VectorContext {
            account: self.account,
            scheme: SchemeId::Xmss,
            nonce: Some(NONCE),
            key: Some(current),
            leaf_floor: 0,
            cannot_sign: None,
        }];
        (wire, known)
    }
}

#[test]
fn a_transaction_that_does_not_need_the_key_spends_no_leaf() {
    let mut device = Device::new(0);
    let plain = compile(pk(1), vec![transfer(pk(1), pk(5), 1)]).wire;
    let keys = device.keys_for(&plain, &[]);
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].leaf, None);
    assert_eq!(device.stored_next_leaf(), 0);
    // Nor does one whose place for the account is already signed, or not
    // even a transaction.
    let _ = device.keys_for(&[1, 2, 3], &[]);
    assert_eq!(device.stored_next_leaf(), 0);
}

#[test]
fn a_transaction_the_key_signs_reserves_one_leaf() {
    let mut device = Device::new(0);
    let (wire, known) = device.wrapped_transfer();
    let keys = device.keys_for(&wire, &known);
    assert_eq!(keys[0].leaf, Some(0));
    assert_eq!(device.stored_next_leaf(), 1);
    // Without the nonce nothing could be signed, so nothing is reserved.
    let mut unknown = known.clone();
    unknown[0].nonce = None;
    assert_eq!(device.keys_for(&wire, &unknown)[0].leaf, None);
    assert_eq!(device.stored_next_leaf(), 1);
}

#[test]
fn a_floor_past_what_this_device_has_used_is_not_taken_from_a_note() {
    let mut device = Device::new(0);
    let (wire, mut known) = device.wrapped_transfer();
    known[0].leaf_floor = 200;
    let press = |device: &mut Device, known: &[VectorContext]| {
        keys_to_sign_with(
            &mut device.vault,
            &mut device.marks,
            &XmssRetryCache::default(),
            &wire,
            &[],
            known,
            FloorsFrom::Note,
        )
    };
    let refused = press(&mut device, &known);
    assert!(matches!(
        refused,
        Err(super::LeafError::FloorPastOwnCount {
            floor: 200,
            own: 0,
            ..
        })
    ));
    // Nothing was spent.
    assert_eq!(device.stored_next_leaf(), 0);
    assert_eq!(device.marks.next_leaf(&device.account, &device_key()), None);

    // A floor at or below this device's count is what signing leaves behind.
    known[0].leaf_floor = 0;
    let keys = press(&mut device, &known).unwrap();
    assert_eq!(keys[0].leaf, Some(0));

    // The account state says so on purpose, and then the floor is its own:
    // a transaction that names a leaf below it is refused, and one built for
    // it is signed.
    device
        .marks
        .raise(&device.account, &device_key(), 200)
        .unwrap();
    known[0].leaf_floor = 200;
    let (at_1, _) = device.wrapped_at(1);
    assert!(matches!(
        device.press(&at_1, &known, FloorsFrom::Note),
        Err(LeafError::LeafBelowFloor {
            named: 1,
            floor: 200,
            ..
        })
    ));
    let (at_200, _) = device.wrapped_at(200);
    let keys = keys_to_sign_with(
        &mut device.vault,
        &mut device.marks,
        &XmssRetryCache::default(),
        &at_200,
        &[],
        &known,
        FloorsFrom::Note,
    )
    .unwrap();
    assert_eq!(keys[0].leaf, Some(200));
}

#[test]
fn a_floor_from_the_chain_does_not_spend_the_leaves_kept_for_rotating() {
    let mut device = Device::new(0);
    // The chain accepts only the leaves kept for rotating, and the
    // transaction was built for the first of them.
    let floor = crate::wallets::vector::XMSS_FORCE_ROTATE_USED;
    let (wire, mut known) = device.wrapped_at(floor);
    known[0].leaf_floor = floor;
    let refused = keys_to_sign_with(
        &mut device.vault,
        &mut device.marks,
        &XmssRetryCache::default(),
        &wire,
        &[],
        &known,
        FloorsFrom::Chain,
    );
    assert!(matches!(refused, Err(super::LeafError::MustRotate(_))));
    assert_eq!(device.stored_next_leaf(), 0);
    assert_eq!(device.marks.next_leaf(&device.account, &device_key()), None);
}

#[test]
fn a_hand_over_to_a_key_not_made_here_records_nothing() {
    let mut device = Device::new(0);
    let site = compile(pk(1), vec![transfer(system_pda(&device.account), pk(5), 1)]).wire;
    let wrap = VectorWrap {
        account: device.account,
        scheme: SchemeId::Xmss,
        key: vec![7; SchemeId::Xmss.key_len()],
        nonce: NONCE,
        // Someone else's key.
        next_key: Some(xmss_next_key(&[9; 41], 0).unwrap()),
    };
    let wire = wrap_for_vector(
        &decode_v1_transaction(&site).unwrap(),
        &[wrap],
        pk(1),
        blockhash(2),
        1_000,
    )
    .unwrap();
    let (_, known) = device.wrapped_transfer();
    let refused = keys_to_sign_with(
        &mut device.vault,
        &mut device.marks,
        &XmssRetryCache::default(),
        &wire,
        &[],
        &known,
        FloorsFrom::Chain,
    );
    assert!(matches!(refused, Err(super::LeafError::Rotation(_))));
    assert_eq!(device.stored_next_leaf(), 0);
    assert!(device.marks.possible_nonces(&device.account).is_empty());
}

/// The key the device's wallet signs with: its seed is `[1; 32]`.
fn device_key() -> Vec<u8> {
    xmss_from_seed(&[1; 32])
        .unwrap()
        .verifying_key()
        .to_bytes()
        .to_vec()
}

#[test]
fn a_leaf_named_below_what_this_device_has_used_is_refused_with_the_leaf_to_build_for() {
    let mut device = Device::new(0);
    // Leaves 0 to 4 signed here, and none of them landed: the chain says 0.
    device
        .marks
        .raise(&device.account, &device_key(), 5)
        .unwrap();
    let (wire, known) = device.wrapped_transfer();
    let refused = device.press(&wire, &known, FloorsFrom::Chain);
    let Err(
        error @ LeafError::LeafBelowFloor {
            named: 0, floor: 5, ..
        },
    ) = refused
    else {
        panic!("{:?}", refused.err());
    };
    assert!(error.to_string().contains("enter leaf 5"), "{error}");
    // Nothing was recorded.
    assert_eq!(device.stored_next_leaf(), 0);
    assert!(device.marks.possible_nonces(&device.account).is_empty());

    // The wrap made on this device starts from its own count.
    let data = device.vault.data().unwrap();
    assert_eq!(
        local_leaf_floor(&data.wallets, &device.marks, &device.account),
        Some(5)
    );
    assert_eq!(local_leaf_floor(&data.wallets, &device.marks, &pk(9)), None);
    let (rebuilt, known) = device.wrapped_at(5);
    let keys = device.keys_for(&rebuilt, &known);
    assert_eq!(keys[0].leaf, Some(5));
    assert_eq!(device.stored_next_leaf(), 6);
}

#[test]
fn a_leaf_named_above_the_lowest_left_is_not_signed_with() {
    let mut device = Device::new(0);
    let (wire, known) = device.wrapped_at(9);
    // Neither the chain nor this device has used leaves 0 to 8.
    for floors in [FloorsFrom::Chain, FloorsFrom::Note] {
        assert!(matches!(
            device.press(&wire, &known, floors),
            Err(LeafError::FloorPastOwnCount {
                floor: 9,
                own: 0,
                ..
            })
        ));
    }
    assert_eq!(device.stored_next_leaf(), 0);
    // The chain says they are used: then it is the lowest left.
    let mut read = known.clone();
    read[0].leaf_floor = 9;
    assert_eq!(device.keys_for(&wire, &read)[0].leaf, Some(9));
}

#[test]
fn the_same_transaction_signed_again_after_a_restart_spends_no_leaf() {
    let mut device = Device::new(0);
    let (wire, known) = device.wrapped_transfer();
    let ctx = AuthContext { vector: &known };
    let first = device.keys_for(&wire, &known);
    assert_eq!((first[0].leaf, device.stored_next_leaf()), (Some(0), 1));
    let signed = sign_vector_authorizations(&wire, &first, &ctx).unwrap();

    device.restart();
    let again = device.keys_for(&wire, &known);
    assert_eq!(
        (again[0].leaf, again[0].salt),
        (first[0].leaf, first[0].salt)
    );
    assert_eq!(device.stored_next_leaf(), 1);
    // The same leaf and salt over the same message: the same signature.
    let resigned = sign_vector_authorizations(&wire, &again, &ctx).unwrap();
    assert_eq!(resigned.wire, signed.wire);
}

#[test]
fn the_last_leaf_cannot_be_named_to_keep_the_key() {
    let key = device_key();
    assert!(xmss_keep(&key, XMSS_LEAVES - 1).is_err());
}

/// The close the app builds signs as any wrapped transaction does: one press
/// reserves the leaf its `Verify` names, and the key signs with it.
#[test]
fn a_close_reserves_its_leaf_and_signs_like_any_wrap() {
    let mut device = Device::new(0);
    let wrap = VectorWrap {
        account: device.account,
        scheme: SchemeId::Xmss,
        key: vec![7; SchemeId::Xmss.key_len()],
        nonce: NONCE,
        next_key: Some(xmss_keep(&device_key(), 0).unwrap()),
    };
    let wire = wrap_close(&wrap, pk(9), pk(1), blockhash(2), 1_000).unwrap();
    let (_, known) = device.wrapped_transfer();
    let keys = device.keys_for(&wire, &known);
    assert_eq!(keys[0].leaf, Some(0));
    assert_eq!(device.stored_next_leaf(), 1);
    let signed = sign_vector_authorizations(&wire, &keys, &AuthContext { vector: &known }).unwrap();
    assert_eq!(signed.signed, 1);
}

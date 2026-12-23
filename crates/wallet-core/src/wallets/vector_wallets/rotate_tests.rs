//! Tests of Rotate key on a device that reads the account itself.

use super::leaves::{
    local_leaf_floor, recovery_attempts_left, reserve_leaf, LeafError, LeafFor, LeafMarks,
};
use super::moves::MoveUnproven;
use super::rotate::{
    adopt_account_state, adopt_account_state_found, sign_rotation, sign_rotation_from_read,
    AnotherAttempt, RotationFromRead,
};
use super::rotation::KeySearch;
use crate::ids::WalletId;
use crate::keys::derive::Bip39Seed;
use crate::transport::protocol::{AccountState, KeyRotation, MoveProof};
use crate::wallets::record::{Authority, WalletRecord};
use crate::wallets::vault::Vault;
use crate::wallets::vector::{
    new_xmss_authority, rotation_message, tree_key, xmss_update, SchemeId, VectorSigner,
    PROGRAM_ID, XMSS_FORCE_ROTATE_USED, XMSS_LEAVES, XMSS_RECOVERY_FROM, XMSS_RECOVERY_LEAVES,
};
use sha2::{Digest as _, Sha256};
use solana_pubkey::Pubkey;
use wallet_vault::{MemoryStore, SecretBytes};

const PHRASE: &str = "legal winner thank year wave sausage worth useful legal winner thank yellow";

struct Device {
    vault: Vault<MemoryStore>,
    marks: LeafMarks<MemoryStore>,
    wallet: WalletId,
    account: Pubkey,
}

impl Device {
    fn with(record: WalletRecord) -> Self {
        let mut vault = Vault::new(MemoryStore::new());
        vault.create("pw").unwrap();
        let (wallet, account) = (record.id, record.vector_account().unwrap());
        vault.change(|data| data.wallets.push(record)).unwrap();
        Self {
            vault,
            marks: LeafMarks::open(MemoryStore::new()),
            wallet,
            account,
        }
    }

    /// An XMSS wallet typed in from its recovery phrase on this device.
    fn restored() -> Self {
        Self::with(
            WalletRecord::vector_from_phrase("Tree", SchemeId::Xmss, PROGRAM_ID, PHRASE, true)
                .unwrap(),
        )
    }

    /// An XMSS wallet whose words were made here: no copy signs with it.
    fn fresh_phrase() -> Self {
        Self::with(
            WalletRecord::vector_from_phrase("Tree", SchemeId::Xmss, PROGRAM_ID, PHRASE, false)
                .unwrap(),
        )
    }

    /// An XMSS wallet of a key made here, from no phrase.
    fn made_here() -> Self {
        let (public, secret) = new_xmss_authority();
        Self::with(WalletRecord::vector(
            "Tree",
            SchemeId::Xmss,
            PROGRAM_ID,
            public,
            Authority::Held {
                secret: SecretBytes(secret),
                next_leaf: 0,
            },
        ))
    }

    fn record(&self) -> &WalletRecord {
        let data = self.vault.data().unwrap();
        data.wallets.iter().find(|w| w.id == self.wallet).unwrap()
    }

    /// The key the account holds now, as this device has it.
    fn key(&self) -> Vec<u8> {
        VectorSigner::from_record(&self.vault.data().unwrap().wallets, self.wallet)
            .unwrap()
            .key()
    }

    /// What the node has of the account: at `nonce`, holding the key this
    /// device signs with, with `floor` leaves used.
    fn read(&self, nonce: [u8; 32], floor: u32) -> AccountState {
        AccountState {
            account: self.account.to_bytes(),
            verifier: SchemeId::Xmss.verifier().to_bytes(),
            nonce,
            leaf_floor: floor,
            key: self.key(),
        }
    }

    fn press(&mut self, read: &AccountState) -> Result<RotationFromRead, LeafError> {
        self.press_with(read, None)
    }

    /// Pressed with the proof the node shows of the move that left the
    /// account at `read`.
    fn press_with(
        &mut self,
        read: &AccountState,
        proof: Option<&MoveProof>,
    ) -> Result<RotationFromRead, LeafError> {
        sign_rotation_from_read(
            &mut self.vault,
            &mut self.marks,
            self.wallet,
            read,
            None,
            proof,
            None,
        )
    }

    /// Pressed, then, when the person is asked about another attempt, that
    /// attempt confirmed at the read it was shown with.
    fn press_another(&mut self, read: &AccountState) -> Result<RotationFromRead, LeafError> {
        match self.press(read)? {
            RotationFromRead::Another(shown) => self.confirm(read, &shown),
            other => Ok(other),
        }
    }

    /// `shown` confirmed, and the account read again as `read`.
    fn confirm(
        &mut self,
        read: &AccountState,
        shown: &AnotherAttempt,
    ) -> Result<RotationFromRead, LeafError> {
        sign_rotation_from_read(
            &mut self.vault,
            &mut self.marks,
            self.wallet,
            read,
            None,
            None,
            Some(shown),
        )
    }

    fn signed_another(&mut self, read: &AccountState) -> KeyRotation {
        match self.press_another(read).unwrap() {
            RotationFromRead::Signed(rotation) => rotation,
            other => panic!("{other:?}"),
        }
    }

    /// The leaf this device would use next of the key it holds.
    fn own_mark(&self) -> Option<u32> {
        self.marks.next_leaf(&self.account, &self.key())
    }

    fn signed(&mut self, read: &AccountState) -> KeyRotation {
        match self.press(read).unwrap() {
            RotationFromRead::Signed(rotation) => rotation,
            other => panic!("{other:?}"),
        }
    }

    fn attempts_left(&self) -> Option<u32> {
        recovery_attempts_left(&self.vault, &self.marks, self.wallet)
    }

    fn restored_flag(&self) -> bool {
        self.record().vector_phrase().unwrap().restored
    }

    /// The account's nonce once `rotation`'s signature at `nonce` landed.
    fn landed_at(&self, rotation: &KeyRotation, nonce: &[u8; 32]) -> [u8; 32] {
        let account = self.record().vector_account().unwrap();
        let signed = rotation
            .signed
            .iter()
            .find(|signed| signed.nonce == *nonce)
            .unwrap();
        let leaf = u32::from_be_bytes(signed.signature[..4].try_into().unwrap());
        rotation_message(account, &xmss_update(leaf + 1), &rotation.next_key, nonce).unwrap()
    }
}

fn leaf_of(rotation: &KeyRotation) -> u32 {
    u32::from_be_bytes(rotation.signed[0].signature[..4].try_into().unwrap())
}

/// What the node shows of `rotation` once its first signature landed and
/// left the account at `after`: the state, holding its next key at leaf 0,
/// and the proof of the signature that moved it.
fn landed(device: &Device, rotation: &KeyRotation, after: [u8; 32]) -> (AccountState, MoveProof) {
    let state = AccountState {
        nonce: after,
        leaf_floor: 0,
        key: rotation.next_key.clone(),
        ..device.read(after, 0)
    };
    let proof = MoveProof {
        account: state.account,
        nonce: after,
        signature_sha256: Sha256::digest(&rotation.signed[0].signature).into(),
    };
    (state, proof)
}

#[test]
fn a_restored_wallet_with_no_state_is_told_to_scan_one_where_it_cannot_read() {
    let mut device = Device::restored();
    let err = sign_rotation(&mut device.vault, &mut device.marks, device.wallet).unwrap_err();
    assert!(matches!(err, LeafError::RestoredNoState(_)), "{err}");
    // Not "sign one transaction for it": a restored wallet signs none.
    assert!(!err.to_string().contains("sign one transaction"), "{err}");
    assert_eq!(device.attempts_left(), Some(XMSS_RECOVERY_LEAVES));
}

#[test]
fn a_restored_wallet_rotates_at_the_nonce_it_read_with_its_last_leaf() {
    let mut device = Device::restored();
    let read = device.read([4; 32], 3);
    let rotation = device.signed(&read);
    assert_eq!(rotation.signed.len(), 1);
    assert_eq!(rotation.signed[0].nonce, [4; 32]);
    assert_eq!(leaf_of(&rotation), XMSS_LEAVES - 1);
    assert_eq!(device.attempts_left(), Some(XMSS_RECOVERY_LEAVES - 1));
    // Still restored: it is whole only once the rotation lands.
    assert!(device.restored_flag());
}

#[test]
fn pressed_again_at_the_same_nonce_it_shows_what_it_signed_and_spends_nothing() {
    let mut device = Device::restored();
    let read = device.read([4; 32], 0);
    let first = device.signed(&read);
    let again = device.signed(&read);
    assert_eq!(again, first);
    assert_eq!(device.attempts_left(), Some(XMSS_RECOVERY_LEAVES - 1));
}

#[test]
fn once_the_nonce_moved_another_attempt_waits_for_a_yes_and_spends_nothing() {
    let mut device = Device::restored();
    let first = device.signed(&device.read([4; 32], 0));
    let marks_before = device.own_mark();
    // A node that moves the nonce, or lies about it, gets no signature on
    // a press alone: four of these would spend every attempt.
    for nonce in [[5; 32], [6; 32], [7; 32], [8; 32]] {
        assert_eq!(
            device.press(&device.read(nonce, 1)).unwrap(),
            RotationFromRead::Another(AnotherAttempt {
                label: "Tree".into(),
                earlier: Some([4; 32]),
                now: nonce,
                key: device.key(),
                floor: 1,
                other_key: false,
                left: XMSS_RECOVERY_LEAVES - 1,
            })
        );
    }
    assert_eq!(device.attempts_left(), Some(XMSS_RECOVERY_LEAVES - 1));
    // Nothing of the reads was taken either.
    assert_eq!(device.own_mark(), marks_before);
    // Sending the earlier one again: at its nonce, the signature kept is
    // shown again, and nothing is spent.
    assert_eq!(device.signed(&device.read([4; 32], 0)), first);
    assert_eq!(device.attempts_left(), Some(XMSS_RECOVERY_LEAVES - 1));
}

#[test]
fn the_last_attempt_too_waits_for_a_yes() {
    let mut device = Device::restored();
    device.signed(&device.read([4; 32], 0));
    device.signed_another(&device.read([5; 32], 0));
    device.signed_another(&device.read([6; 32], 0));
    assert_eq!(device.attempts_left(), Some(1));
    assert!(matches!(
        device.press(&device.read([7; 32], 0)).unwrap(),
        RotationFromRead::Another(AnotherAttempt { left: 1, .. })
    ));
    device.signed_another(&device.read([7; 32], 0));
    assert_eq!(device.attempts_left(), Some(0));
    // None left: no question, the refusal says what to do.
    let err = device.press(&device.read([8; 32], 0)).unwrap_err();
    assert!(matches!(err, LeafError::RecoverySpent(_)), "{err}");
    assert!(err.to_string().contains("another device"), "{err}");
    assert!(
        err.to_string()
            .contains("Send the rotations kept here again"),
        "{err}"
    );
}

#[test]
fn leaf_marks_lost_while_an_attempt_is_out_never_sign_the_last_leaf_again() {
    let mut device = Device::restored();
    let first = device.signed(&device.read([4; 32], 0));
    assert_eq!(leaf_of(&first), XMSS_LEAVES - 1);
    // The leaf marks are lost: the kept rotation and their count with them.
    // The vault still counts the attempt, so the next one is asked about,
    // and signs with the leaf below.
    device.marks = LeafMarks::open(MemoryStore::new());
    assert_eq!(device.attempts_left(), Some(XMSS_RECOVERY_LEAVES - 1));
    let read = device.read([5; 32], 0);
    let shown = match device.press(&read).unwrap() {
        RotationFromRead::Another(shown) => shown,
        other => panic!("signed with no yes: {other:?}"),
    };
    assert_eq!(shown.earlier, None);
    assert_eq!(shown.left, XMSS_RECOVERY_LEAVES - 1);
    let second = match device.confirm(&read, &shown).unwrap() {
        RotationFromRead::Signed(rotation) => rotation,
        other => panic!("{other:?}"),
    };
    assert_eq!(leaf_of(&second), XMSS_LEAVES - 2);
    assert_eq!(device.attempts_left(), Some(XMSS_RECOVERY_LEAVES - 2));
}

#[test]
fn a_vault_put_back_from_before_an_attempt_leaves_the_count_to_the_marks() {
    let mut device = Device::restored();
    let first = device.signed(&device.read([4; 32], 0));
    assert_eq!(leaf_of(&first), XMSS_LEAVES - 1);
    assert_eq!(
        device
            .record()
            .vector_phrase()
            .unwrap()
            .recovery_spent_now(),
        1
    );
    // The vault comes back from a copy made before the attempt.
    let wallet = device.wallet;
    device
        .vault
        .change(|data| {
            let record = data.wallets.iter_mut().find(|w| w.id == wallet).unwrap();
            record.vector_phrase_mut().unwrap().recovery_spent.clear();
        })
        .unwrap();
    assert_eq!(device.attempts_left(), Some(XMSS_RECOVERY_LEAVES - 1));
    let second = device.signed_another(&device.read([5; 32], 0));
    assert_eq!(leaf_of(&second), XMSS_LEAVES - 2);
    // Both files count it now.
    assert_eq!(
        device
            .record()
            .vector_phrase()
            .unwrap()
            .recovery_spent_now(),
        2
    );
    assert_eq!(device.marks.recovery_used(&device.key()), 2);
}

#[test]
fn once_the_nonce_moved_and_another_attempt_is_confirmed_it_signs_with_the_leaf_below() {
    let mut device = Device::restored();
    let first = device.signed(&device.read([4; 32], 0));
    let second = device.signed_another(&device.read([5; 32], 1));
    assert_eq!(second.signed.len(), 1);
    assert_eq!(second.signed[0].nonce, [5; 32]);
    assert_eq!(leaf_of(&first), XMSS_LEAVES - 1);
    assert_eq!(leaf_of(&second), XMSS_LEAVES - 2);
    assert_eq!(device.attempts_left(), Some(XMSS_RECOVERY_LEAVES - 2));
}

#[test]
fn once_its_own_rotation_landed_the_next_key_is_installed_and_nothing_more_is_signed() {
    let mut device = Device::restored();
    let rotation = device.signed(&device.read([4; 32], 0));
    let after = device.landed_at(&rotation, &[4; 32]);
    let (read, proof) = landed(&device, &rotation, after);
    assert_eq!(
        device.press_with(&read, Some(&proof)).unwrap(),
        RotationFromRead::Landed {
            label: "Tree".into()
        }
    );
    assert_eq!(device.key(), rotation.next_key);
    assert!(!device.restored_flag());
    assert_eq!(device.record().vector_phrase().unwrap().index, 1);
    // The wallet is whole: no leaf kept for recovery is counted any more.
    assert_eq!(device.attempts_left(), None);
    assert_eq!(device.marks.kept_rotation(&device.account), None);
}

#[test]
fn a_sign_press_right_after_its_own_move_takes_it_with_the_proof_first() {
    use super::leaves::{install_landed_rotations, moves_landed_unseen, MoveSeen};
    use crate::wallets::relay::VectorContext;

    let mut device = Device::fresh_phrase();
    let rotation = device.signed(&device.read([4; 32], 0));
    let after = device.landed_at(&rotation, &[4; 32]);
    let (read, proof) = landed(&device, &rotation, after);
    let known = [VectorContext {
        account: device.account,
        scheme: SchemeId::Xmss,
        nonce: Some(after),
        key: Some(rotation.next_key.clone()),
        leaf_floor: 0,
        cannot_sign: None,
    }];
    // What Review and Sign looks for before it chooses keys.
    assert_eq!(
        moves_landed_unseen(&device.vault, &device.marks, &known),
        [device.wallet]
    );
    // The nonce alone is refused, as before.
    let seen = MoveSeen::Nonce { read_here: true };
    let refused = install_landed_rotations(&mut device.vault, &mut device.marks, &known, seen);
    assert!(
        matches!(
            refused,
            Err(LeafError::MoveUnseen {
                read_here: true,
                ..
            })
        ),
        "{refused:?}"
    );
    // Taken with the proof the node shows, through the one rule.
    let adopted = adopt_account_state_found(
        &mut device.vault,
        &mut device.marks,
        &read,
        None,
        Some(&proof),
    )
    .unwrap();
    assert!(!adopted.restored);
    assert_eq!(device.key(), rotation.next_key);
    assert!(moves_landed_unseen(&device.vault, &device.marks, &known).is_empty());
    install_landed_rotations(&mut device.vault, &mut device.marks, &known, seen).unwrap();
    assert!(!device.restored_flag());
}

#[test]
fn a_move_with_no_proof_found_is_not_taken_fresh_before_signing() {
    use super::leaves::moves_landed_unseen;
    use crate::wallets::relay::VectorContext;

    let mut device = Device::fresh_phrase();
    let rotation = device.signed(&device.read([4; 32], 0));
    let after = device.landed_at(&rotation, &[4; 32]);
    let (read, _) = landed(&device, &rotation, after);
    let known = [VectorContext {
        account: device.account,
        scheme: SchemeId::Xmss,
        nonce: Some(after),
        key: Some(rotation.next_key.clone()),
        leaf_floor: 0,
        cannot_sign: None,
    }];
    assert_eq!(
        moves_landed_unseen(&device.vault, &device.marks, &known),
        [device.wallet]
    );
    // The node listed no move this device made: the same rule takes the
    // key as a restored copy's, and signing then asks for Rotate key.
    let adopted =
        adopt_account_state_found(&mut device.vault, &mut device.marks, &read, None, None).unwrap();
    assert!(adopted.restored);
    assert!(device.restored_flag());
}

#[test]
fn a_landing_nothing_shows_was_its_own_takes_the_next_key_restored() {
    // The rotation's digest alone: every copy that signed at that nonce
    // signed the same message.
    for fresh in [false, true] {
        let mut device = if fresh {
            Device::fresh_phrase()
        } else {
            Device::restored()
        };
        let rotation = device.signed(&device.read([4; 32], 0));
        let after = device.landed_at(&rotation, &[4; 32]);
        let (read, proof) = landed(&device, &rotation, after);
        assert_eq!(
            device.press(&read).unwrap(),
            RotationFromRead::TakenRestored {
                label: "Tree".into(),
                why: MoveUnproven::NotShown,
            }
        );
        assert_eq!(device.key(), rotation.next_key);
        assert!(device.restored_flag());
        // The proof read later, from a companion brought up to date: the
        // key is this device's alone after all, with no rotation.
        let adopted = adopt_account_state_found(
            &mut device.vault,
            &mut device.marks,
            &read,
            None,
            Some(&proof),
        )
        .unwrap();
        assert!(!adopted.restored);
        assert!(!device.restored_flag());
    }
}

#[test]
fn rotate_key_once_the_proof_is_found_says_the_key_is_its_own_and_signs_nothing() {
    let mut device = Device::fresh_phrase();
    let rotation = device.signed(&device.read([4; 32], 0));
    let after = device.landed_at(&rotation, &[4; 32]);
    let (read, proof) = landed(&device, &rotation, after);
    assert!(matches!(
        device.press(&read).unwrap(),
        RotationFromRead::TakenRestored {
            why: MoveUnproven::NotShown,
            ..
        }
    ));
    assert!(device.restored_flag());
    // Rotate key again, and this time the node shows the move signed here.
    assert_eq!(
        device.press_with(&read, Some(&proof)).unwrap(),
        RotationFromRead::Yours {
            label: "Tree".into()
        }
    );
    assert!(!device.restored_flag());
    assert_eq!(device.key(), rotation.next_key);
    // Nothing was signed: no leaf kept for recovery, no rotation kept.
    assert_eq!(device.marks.kept_rotation(&device.account), None);
    assert_eq!(device.marks.recovery_used(&device.key()), 0);
    // Nor by the vault's count, which signing goes by as much as the marks.
    let phrase = device.record().vector_phrase().unwrap();
    assert_eq!(phrase.index, 1);
    assert_eq!(phrase.recovery_spent_now(), 0);
    assert!(
        phrase.recovery_spent.is_empty(),
        "{:?}",
        phrase.recovery_spent
    );
    assert_eq!(device.attempts_left(), None);
}

#[test]
fn a_proof_once_the_next_key_signed_does_not_make_it_fresh() {
    let mut device = Device::fresh_phrase();
    let rotation = device.signed(&device.read([4; 32], 0));
    let after = device.landed_at(&rotation, &[4; 32]);
    let (read, proof) = landed(&device, &rotation, after);
    // The key signed since it moved: whoever signed holds it.
    let read = AccountState {
        leaf_floor: 1,
        ..read
    };
    assert_eq!(
        device.press_with(&read, Some(&proof)).unwrap(),
        RotationFromRead::TakenRestored {
            label: "Tree".into(),
            why: MoveUnproven::SignedSince,
        }
    );
    assert!(device.restored_flag());
}

#[test]
fn a_wallet_that_has_not_signed_here_takes_the_read_and_signs_there_once() {
    let mut device = Device::made_here();
    let err = sign_rotation(&mut device.vault, &mut device.marks, device.wallet).unwrap_err();
    assert!(matches!(err, LeafError::NoTrail(_)), "{err}");
    let rotation = device.signed(&device.read([6; 32], 2));
    assert_eq!(rotation.signed.len(), 1);
    assert_eq!(rotation.signed[0].nonce, [6; 32]);
    // An ordinary leaf, from the floor the chain gave.
    assert_eq!(leaf_of(&rotation), 2);
}

#[test]
fn a_wallet_with_its_own_trail_signs_where_its_signatures_left_it() {
    let mut device = Device::made_here();
    // It signed at [1; 32] a message whose digest is [2; 32]: the account
    // is at one or the other.
    device
        .marks
        .note_signed(&device.account, &[1; 32], &[2; 32])
        .unwrap();
    // A node that has not seen its last transaction yet.
    let rotation = device.signed(&device.read([1; 32], 0));
    let nonces: Vec<[u8; 32]> = rotation.signed.iter().map(|s| s.nonce).collect();
    assert_eq!(nonces, [[1; 32], [2; 32]]);
    assert_eq!(device.marks.possible_nonces(&device.account).len(), 2 + 2);
}

#[test]
fn a_read_of_another_account_is_refused_before_anything_is_recorded() {
    let mut device = Device::restored();
    let read = AccountState {
        account: [9; 32],
        ..device.read([4; 32], 0)
    };
    let err = device.press(&read).unwrap_err();
    assert!(err.to_string().contains("Nothing was signed"), "{err}");
    assert!(device.marks.possible_nonces(&device.account).is_empty());
    assert_eq!(device.attempts_left(), Some(XMSS_RECOVERY_LEAVES));
}

#[test]
fn a_locked_vault_signs_nothing() {
    let mut device = Device::restored();
    let read = device.read([4; 32], 0);
    device.vault.lock();
    assert!(matches!(device.press(&read), Err(LeafError::Locked)));
    assert!(device.marks.possible_nonces(&device.account).is_empty());
}

#[test]
fn a_wallet_whose_key_is_elsewhere_is_refused() {
    let (public, _) = new_xmss_authority();
    let mut device = Device::with(WalletRecord::vector(
        "Tree",
        SchemeId::Xmss,
        PROGRAM_ID,
        public.clone(),
        Authority::Outside,
    ));
    let read = AccountState {
        account: device.account.to_bytes(),
        verifier: SchemeId::Xmss.verifier().to_bytes(),
        nonce: [4; 32],
        leaf_floor: 0,
        key: public,
    };
    assert!(matches!(
        device.press(&read),
        Err(LeafError::NotStateful(_))
    ));
    assert!(device.marks.possible_nonces(&device.account).is_empty());
}

#[test]
fn a_floor_among_the_leaves_kept_for_recovery_is_refused_and_nothing_is_taken() {
    for floor in [XMSS_RECOVERY_FROM, XMSS_LEAVES - 1, XMSS_LEAVES] {
        let mut device = Device::restored();
        let err = device.press(&device.read([4; 32], floor)).unwrap_err();
        assert!(
            matches!(err, LeafError::FloorInRecovery { floor: f, .. } if f == floor),
            "{err}"
        );
        assert!(err.to_string().contains("Nothing was taken"), "{err}");
        // Not marked: the attempts are all still there, and a read from a
        // node that is right signs at once.
        assert_eq!(device.own_mark(), None);
        assert_eq!(device.attempts_left(), Some(XMSS_RECOVERY_LEAVES));
        assert_eq!(
            leaf_of(&device.signed(&device.read([4; 32], 3))),
            XMSS_LEAVES - 1
        );
    }
}

#[test]
fn a_scanned_state_with_a_floor_among_the_recovery_leaves_is_refused_too() {
    // The airgapped device takes a state scanned from the online one by the
    // same adoption: a fresh wallet and a restored one alike.
    for mut device in [Device::restored(), Device::fresh_phrase()] {
        let read = device.read([4; 32], XMSS_LEAVES);
        let err = adopt_account_state(&mut device.vault, &mut device.marks, &read).unwrap_err();
        assert!(matches!(err, LeafError::FloorInRecovery { .. }), "{err}");
        assert_eq!(device.own_mark(), None);
        assert!(device.marks.possible_nonces(&device.account).is_empty());
    }
}

#[test]
fn the_highest_floor_ordinary_signing_leaves_is_taken() {
    let mut device = Device::made_here();
    let rotation = device.signed(&device.read([6; 32], XMSS_RECOVERY_FROM - 1));
    assert_eq!(leaf_of(&rotation), XMSS_RECOVERY_FROM - 1);
}

#[test]
fn a_floor_read_never_lowers_what_this_device_used() {
    let mut device = Device::fresh_phrase();
    let key = device.key();
    device.marks.raise(&device.account, &key, 40).unwrap();
    // A node behind this device's own signing.
    device.press(&device.read([6; 32], 3)).map(|_| ()).unwrap();
    assert!(device.own_mark().unwrap() > 40);
}

#[test]
fn fresh_and_restored_copies_of_one_key_never_share_a_leaf() {
    // A fresh wallet signs below XMSS_FORCE_ROTATE_USED, and its own
    // rotation below XMSS_RECOVERY_FROM; a restored copy signs only from
    // XMSS_LEAVES - 1 down to XMSS_RECOVERY_FROM. So a fresh copy that comes
    // in unasked beside a restored one cannot reuse a leaf it used.
    const { assert!(XMSS_FORCE_ROTATE_USED < XMSS_RECOVERY_FROM) };
    let mut fresh = Device::fresh_phrase();
    let mut restored = Device::restored();
    assert_eq!(fresh.key(), restored.key());
    let fresh_leaf = leaf_of(&fresh.signed(&fresh.read([6; 32], XMSS_RECOVERY_FROM - 1)));
    let mut restored_leaves = vec![leaf_of(&restored.signed(&restored.read([6; 32], 0)))];
    for nonce in [[7; 32], [8; 32], [9; 32]] {
        restored_leaves.push(leaf_of(&restored.signed_another(&restored.read(nonce, 0))));
    }
    assert!(fresh_leaf < XMSS_RECOVERY_FROM);
    assert_eq!(restored_leaves, [255, 254, 253, 252]);
}

#[test]
fn a_fresh_phrase_wallet_a_read_says_moved_on_comes_restored_and_still_rotates() {
    // A read naming the phrase's next key: either the person moved it on
    // from another copy, or the node lies. Either way the wallet is taken
    // as restored, which costs one rotation and is never a dead end.
    let mut device = Device::fresh_phrase();
    let seed = Bip39Seed::from_phrase(PHRASE, "").unwrap();
    let next = tree_key(&seed, SchemeId::Xmss, 0, 1).unwrap().0;
    let read = AccountState {
        key: next.clone(),
        ..device.read([6; 32], 0)
    };
    let rotation = device.signed(&read);
    assert!(device.restored_flag());
    assert_eq!(device.key(), next);
    assert_eq!(leaf_of(&rotation), XMSS_LEAVES - 1);
}

#[test]
fn a_key_found_away_from_the_window_is_taken_without_another_search() {
    let mut device = Device::fresh_phrase();
    let seed = Bip39Seed::from_phrase(PHRASE, "").unwrap();
    let next = tree_key(&seed, SchemeId::Xmss, 0, 1).unwrap().0;
    let read = AccountState {
        key: next.clone(),
        ..device.read([6; 32], 0)
    };
    let found = device
        .vault
        .data()
        .unwrap()
        .search_vector_key(&device.account, &next);
    assert_eq!(found, Some(KeySearch::At(1)));
    let pressed = sign_rotation_from_read(
        &mut device.vault,
        &mut device.marks,
        device.wallet,
        &read,
        found.as_ref(),
        None,
        None,
    )
    .unwrap();
    assert!(matches!(pressed, RotationFromRead::Signed(_)));
    assert_eq!(device.key(), next);
    // A search that found nothing refuses, without searching again.
    let mut other = Device::fresh_phrase();
    let unknown = AccountState {
        key: vec![7; next.len()],
        ..other.read([6; 32], 0)
    };
    let err = sign_rotation_from_read(
        &mut other.vault,
        &mut other.marks,
        other.wallet,
        &unknown,
        Some(&KeySearch::NotFound { searched: 257 }),
        None,
        None,
    )
    .unwrap_err();
    assert!(err.to_string().contains("257"), "{err}");
}

#[test]
fn copies_that_rotate_at_one_nonce_never_both_come_in_fresh_on_the_next_key() {
    // A fresh copy and a restored one sign the move at the same nonce, to
    // the same next key, each with a leaf of its own: the `Verify` carries
    // the leaf after it, so their digests differ. Either way the account
    // ends holding the same next key, and the signature that landed tells
    // whose it was.
    for fresh_lands in [true, false] {
        let mut fresh = Device::fresh_phrase();
        let mut restored = Device::restored();
        let by_fresh = fresh.signed(&fresh.read([6; 32], 0));
        let by_restored = restored.signed(&restored.read([6; 32], 0));
        assert_eq!(by_fresh.next_key, by_restored.next_key);
        let fresh_after = fresh.landed_at(&by_fresh, &[6; 32]);
        let restored_after = restored.landed_at(&by_restored, &[6; 32]);
        assert_ne!(fresh_after, restored_after);
        let (winner, after) = if fresh_lands {
            (&by_fresh, fresh_after)
        } else {
            (&by_restored, restored_after)
        };
        let (read, proof) = landed(&fresh, winner, after);

        let mut outcomes = Vec::new();
        for device in [&mut fresh, &mut restored] {
            outcomes.push(device.press_with(&read, Some(&proof)).unwrap());
            assert_eq!(device.key(), winner.next_key);
        }
        let (won, lost) = if fresh_lands {
            (&mut fresh, &mut restored)
        } else {
            (&mut restored, &mut fresh)
        };
        let label = || "Tree".to_string();
        let (won_said, lost_said) = if fresh_lands {
            (&outcomes[0], &outcomes[1])
        } else {
            (&outcomes[1], &outcomes[0])
        };
        assert_eq!(*won_said, RotationFromRead::Landed { label: label() });
        assert_eq!(
            *lost_said,
            RotationFromRead::TakenRestored {
                label: label(),
                why: MoveUnproven::AnotherCopy,
            }
        );
        assert!(!won.restored_flag());
        assert!(lost.restored_flag());

        // So they never share a leaf of the next key either: the copy whose
        // move landed signs from its first leaf, the other only with the
        // leaves kept for recovery.
        let won_leaf = leaf_of(&won.signed(&won.read(after, 0)));
        let lost_leaf = leaf_of(&lost.signed(&lost.read(after, 0)));
        assert_eq!(won_leaf, 0);
        assert_eq!(lost_leaf, XMSS_LEAVES - 1);
    }
}

/// The account holding the next key is what shows a rotation landed: the
/// move takes a `Migrate` and then the new key's `Initialize`, and the
/// nonce the second leaves is no one's to tell in advance.
#[test]
fn a_node_naming_the_next_key_at_another_nonce_lands_the_rotation() {
    let mut device = Device::restored();
    let first = device.signed(&device.read([4; 32], 0));
    let next = first.next_key.clone();
    // The node says the account holds `next`, at a nonce that is not the
    // rotation's digest, with no proof of which signature moved it.
    let read = AccountState {
        key: next.clone(),
        ..device.read([9; 32], 0)
    };
    let pressed = device.press(&read).unwrap();
    assert!(
        matches!(
            pressed,
            RotationFromRead::TakenRestored {
                why: MoveUnproven::NotShown,
                ..
            }
        ),
        "{pressed:?}"
    );
    // Taken as landed, and as restored: no proof showed it was this copy's.
    assert!(device.marks.kept_rotation(&device.account).is_none());
    assert_eq!(device.key(), next);
    assert!(device.restored_flag());
}

#[test]
fn a_confirmed_attempt_signs_only_at_the_state_the_person_was_shown() {
    let mut device = Device::restored();
    device.signed(&device.read([4; 32], 0));
    let RotationFromRead::Another(shown) = device.press(&device.read([5; 32], 0)).unwrap() else {
        panic!("asked");
    };
    let left = device.attempts_left();
    // Read again before signing, and the node says something else now: a
    // nonce, a key or a floor of its own.
    let seed = Bip39Seed::from_phrase(PHRASE, "").unwrap();
    let other_key = tree_key(&seed, SchemeId::Xmss, 0, 3).unwrap().0;
    for changed in [
        device.read([6; 32], 0),
        device.read([5; 32], 2),
        AccountState {
            key: other_key,
            ..device.read([5; 32], 0)
        },
    ] {
        let again = device.confirm(&changed, &shown).unwrap();
        assert!(
            matches!(&again, RotationFromRead::Another(attempt) if attempt.shows(&changed)),
            "{again:?}"
        );
        assert_eq!(device.attempts_left(), left);
    }
    // At the state shown, it signs.
    let read = device.read([5; 32], 0);
    assert!(matches!(
        device.confirm(&read, &shown).unwrap(),
        RotationFromRead::Signed(_)
    ));
}

#[test]
fn the_attempts_left_on_another_key_count_the_vault_as_signing_does() {
    use crate::wallets::record::RecoverySpent;

    let mut device = Device::restored();
    device.signed(&device.read([4; 32], 0));
    // Key number 5 of the phrase spent three recovery leaves by the vault's
    // count, and none by the marks: lost, or put back from before.
    let wallet = device.wallet;
    device
        .vault
        .change(|data| {
            let record = data.wallets.iter_mut().find(|w| w.id == wallet).unwrap();
            let phrase = record.vector_phrase_mut().unwrap();
            phrase
                .recovery_spent
                .push(RecoverySpent { key: 5, spent: 3 });
        })
        .unwrap();
    let seed = Bip39Seed::from_phrase(PHRASE, "").unwrap();
    let other = tree_key(&seed, SchemeId::Xmss, 0, 5).unwrap().0;
    let read = AccountState {
        key: other.clone(),
        ..device.read([10; 32], 0)
    };
    let asked = |found: Option<&KeySearch>, device: &mut Device| match sign_rotation_from_read(
        &mut device.vault,
        &mut device.marks,
        device.wallet,
        &read,
        found,
        None,
        None,
    )
    .unwrap()
    {
        RotationFromRead::Another(attempt) => attempt,
        other => panic!("{other:?}"),
    };
    let found = asked(Some(&KeySearch::At(5)), &mut device);
    assert!(found.other_key);
    assert_eq!(found.left, XMSS_RECOVERY_LEAVES - 3);
    // Not found among the phrase's keys: the marks are all there is.
    assert_eq!(asked(None, &mut device).left, XMSS_RECOVERY_LEAVES);
}

/// The same words make the same keys for two accounts: here a wallet made
/// under an earlier deployment of the Vector program, and the same key added
/// again under this one.
#[test]
fn two_accounts_of_the_same_words_never_sign_with_one_leaf() {
    let earlier_program = Pubkey::new_from_array([8; 32]);
    let of = |program| {
        WalletRecord::vector_from_phrase("Tree", SchemeId::Xmss, program, PHRASE, true).unwrap()
    };
    let mut device = Device::with(of(earlier_program));
    let rotate = |device: &mut Device| {
        // Asked first, once a leaf kept for recovery is used, whichever
        // account it was used for.
        let rotation = device.signed_another(&device.read([4; 32], 0));
        let after = device.landed_at(&rotation, &[4; 32]);
        let (read, proof) = landed(device, &rotation, after);
        device.press_with(&read, Some(&proof)).unwrap();
        assert!(!device.restored_flag());
        leaf_of(&rotation)
    };
    let sign = |device: &mut Device| {
        let key = device.key();
        reserve_leaf(
            &mut device.vault,
            &mut device.marks,
            device.wallet,
            &key,
            None,
            LeafFor::Other,
        )
        .unwrap()
        .leaf
    };
    let first_key = device.key();
    assert_eq!(rotate(&mut device), XMSS_LEAVES - 1);
    let next_key = device.key();
    assert_eq!([(); 3].map(|()| sign(&mut device)), [0, 1, 2]);

    let second = of(PROGRAM_ID);
    let earlier = std::mem::replace(&mut device.wallet, second.id);
    let earlier_account = std::mem::replace(&mut device.account, second.vector_account().unwrap());
    assert_ne!(device.account, earlier_account);
    device
        .vault
        .change(|data| data.wallets.push(second))
        .unwrap();
    // The same first key, one leaf kept for recovery short.
    assert_eq!(device.key(), first_key);
    assert_eq!(device.attempts_left(), Some(XMSS_RECOVERY_LEAVES - 1));
    assert_eq!(rotate(&mut device), XMSS_LEAVES - 2);
    // And the same next key, which goes on after the leaves it used for the
    // other account, here and where a transaction is built.
    assert_eq!(device.key(), next_key);
    assert_eq!(device.own_mark(), Some(0));
    let floor = |device: &Device| {
        let data = device.vault.data().unwrap();
        local_leaf_floor(&data.wallets, &device.marks, &device.account)
    };
    assert_eq!(floor(&device), Some(3));
    assert_eq!([(); 2].map(|()| sign(&mut device)), [3, 4]);
    // Back at the first account, past what the second used.
    (device.wallet, device.account) = (earlier, earlier_account);
    assert_eq!(floor(&device), Some(5));
    assert_eq!(sign(&mut device), 5);
}

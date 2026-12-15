//! Tests of Rotate key on a device that reads the account itself.

use super::leaves::{recovery_attempts_left, LeafError, LeafMarks};
use super::rotate::{sign_rotation, sign_rotation_from_read, RotationFromRead};
use crate::ids::WalletId;
use crate::transport::protocol::{AccountState, KeyRotation};
use crate::wallets::record::{Authority, WalletRecord};
use crate::wallets::vault::Vault;
use crate::wallets::vector::{
    new_xmss_authority, rotation_message, xmss_next_key, SchemeId, VectorSigner, PROGRAM_ID,
    XMSS_LEAVES, XMSS_RECOVERY_LEAVES,
};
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
        sign_rotation_from_read(&mut self.vault, &mut self.marks, self.wallet, read)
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
        let created_with = self.record().kind.vector_settings().unwrap().key.to_vec();
        let named = xmss_next_key(&rotation.next_key, 0).unwrap();
        rotation_message(SchemeId::Xmss, &created_with, &named, nonce).unwrap()
    }
}

fn leaf_of(rotation: &KeyRotation) -> u32 {
    u32::from_be_bytes(rotation.signed[0].signature[..4].try_into().unwrap())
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
fn once_the_nonce_moved_it_signs_again_with_the_leaf_below() {
    let mut device = Device::restored();
    let first = device.signed(&device.read([4; 32], 0));
    let second = device.signed(&device.read([5; 32], 1));
    assert_eq!(second.signed.len(), 1);
    assert_eq!(second.signed[0].nonce, [5; 32]);
    assert_eq!(leaf_of(&first), XMSS_LEAVES - 1);
    assert_eq!(leaf_of(&second), XMSS_LEAVES - 2);
    assert_eq!(device.attempts_left(), Some(XMSS_RECOVERY_LEAVES - 2));
}

#[test]
fn once_it_landed_the_next_key_is_installed_and_nothing_more_is_signed() {
    let mut device = Device::restored();
    let rotation = device.signed(&device.read([4; 32], 0));
    let after = device.landed_at(&rotation, &[4; 32]);
    let read = AccountState {
        nonce: after,
        leaf_floor: 0,
        key: rotation.next_key.clone(),
        ..device.read([4; 32], 0)
    };
    assert_eq!(
        device.press(&read).unwrap(),
        RotationFromRead::Landed {
            label: "Tree".into()
        }
    );
    assert_eq!(device.key(), rotation.next_key);
    assert!(!device.restored_flag());
    assert_eq!(device.record().vector_phrase().unwrap().index, 1);
    // The wallet is whole: no leaf kept for recovery is counted any more.
    assert_eq!(device.attempts_left(), None);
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

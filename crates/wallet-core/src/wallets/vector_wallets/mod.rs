//! What the wallets of this device do with their Vector accounts: whether
//! the app offers them, the keys it holds for them, the leaves a hash-based
//! key has spent, and the move to a next key.
//!
//! The protocol itself, which needs no wallet, is [`super::vector`].

mod arrival;
mod held;
mod leaves;
mod moves;
mod rotate;
mod rotation;

#[cfg(test)]
mod arrival_tests;
#[cfg(test)]
mod held_tests;
#[cfg(test)]
mod keys_to_sign_tests;
#[cfg(test)]
mod leaves_tests;
#[cfg(test)]
mod rotate_tests;
#[cfg(test)]
mod rotation_tests;

pub use arrival::{
    decide_xmss_arrival, xmss_account, xmss_arrival, XmssArrival, XmssChain, XmssFacts, XmssSeen,
    XmssUse,
};
pub use held::{held_vector_accounts, local_vector_keys};
pub use leaves::{
    install_landed_rotations, keys_to_sign_with, local_leaf_floor, moves_landed_unseen,
    recovery_attempts_left, reserve, reserve_leaf, reserve_named_leaf, reserve_recovery_leaf,
    FloorsFrom, LeafError, LeafFor, LeafMarks, MoveSeen, Reserved, LEAVES_SKIPPED_WITHOUT_MARK,
};
pub use moves::{
    fresh_after_move, move_proof, move_signature_sha256, moved_by_own_signature, MoveUnproven,
};
pub use rotate::{
    account_state, adopt_account_state, adopt_account_state_found, sign_rotation,
    sign_rotation_from_read, Adopted, AnotherAttempt, RotationFromRead,
};
pub use rotation::{next_key_target, KeySearch, RotationError};

use crate::book::workspace::Workspace;

/// Whether the screens offer Vector wallets: to add one, to show one to a
/// site, and to rebuild a transaction for one.
pub fn offered(workspace: &Workspace) -> bool {
    workspace.vector_wallets
}

#[cfg(test)]
mod tests {
    use super::offered;

    #[test]
    fn vector_wallets_are_offered_only_once_turned_on() {
        let mut workspace = crate::book::workspace::Workspace::default();
        assert!(!offered(&workspace));
        workspace.vector_wallets = true;
        assert!(offered(&workspace));
        // A workspace file from before the setting reads as off.
        let json = serde_json::to_value(crate::book::workspace::Workspace::default()).unwrap();
        let mut older = json.as_object().unwrap().clone();
        older.remove("vectorWallets");
        let read: crate::book::workspace::Workspace =
            serde_json::from_value(serde_json::Value::Object(older)).unwrap();
        assert!(!offered(&read));
    }
}

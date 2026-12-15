//! What Rotate key says before a restored wallet spends another attempt.

use super::{
    another_action, another_attempt_text, AnotherButton, RowAction, CHANGED_SINCE_ASKED,
    ROTATE_PRESS,
};
use wallet_core::vector::AnotherAttempt;

fn attempt(earlier: Option<[u8; 32]>, left: u32) -> AnotherAttempt {
    AnotherAttempt {
        label: "Tree".into(),
        earlier,
        now: [0xab; 32],
        key: vec![1; 41],
        floor: 0,
        other_key: false,
        left,
    }
}

#[test]
fn it_shows_both_nonces_what_is_left_and_that_a_node_can_waste_them() {
    let text = another_attempt_text(&attempt(Some([0x12; 32]), 3));
    assert!(text.contains("signed here at nonce 12121212…"), "{text}");
    assert!(text.contains("is at nonce abababab… now"), "{text}");
    assert!(
        text.contains("3 attempts are left, this one included."),
        "{text}"
    );
    assert!(
        text.contains("A node that is wrong or behind can waste them all"),
        "{text}"
    );
    assert!(
        text.contains("send the earlier rotation again first"),
        "{text}"
    );
}

#[test]
fn the_last_attempt_is_called_so() {
    let text = another_attempt_text(&attempt(None, 1));
    assert!(text.contains("This is the last attempt left."), "{text}");
    assert!(!text.contains("signed here at nonce"), "{text}");
}

#[test]
fn another_key_is_named_with_its_leaves() {
    let text = another_attempt_text(&AnotherAttempt {
        other_key: true,
        floor: 7,
        ..attempt(Some([0x12; 32]), 4)
    });
    assert!(
        text.contains("holds another key than the one this device signs with"),
        "{text}"
    );
    assert!(text.contains("with 7 of its leaves used"), "{text}");
    assert!(!another_attempt_text(&attempt(None, 4)).contains("another key"));
}

#[test]
fn only_sign_another_attempt_confirms_and_only_the_state_it_shows() {
    let shown = attempt(Some([0x12; 32]), 3);
    assert_eq!(
        another_action(AnotherButton::SignAnother, &shown),
        RowAction::Rotate {
            confirmed: Some(shown.clone())
        }
    );
    // Sending the earlier one again signs nothing, and confirms nothing.
    assert_eq!(
        another_action(AnotherButton::SendEarlier, &shown),
        RowAction::Resend
    );
    assert_eq!(
        another_action(AnotherButton::Cancel, &shown),
        RowAction::Close
    );
    // Rotate key itself never confirms another attempt.
    assert_eq!(ROTATE_PRESS, RowAction::Rotate { confirmed: None });
    assert!(CHANGED_SINCE_ASKED.contains("nothing was signed"));
}

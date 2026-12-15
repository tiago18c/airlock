//! What Rotate key says before a restored wallet spends another attempt.

use super::another_attempt_text;
use wallet_core::vector::AnotherAttempt;

fn attempt(earlier: Option<[u8; 32]>, left: u32) -> AnotherAttempt {
    AnotherAttempt {
        label: "Tree".into(),
        earlier,
        now: [0xab; 32],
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

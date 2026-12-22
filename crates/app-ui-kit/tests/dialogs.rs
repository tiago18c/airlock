//! A dialog is a `Modal` (`ui/modal.rs`), which gives it its name, the
//! keyboard and Escape. The screens are written in `rsx!`, so this reads
//! their sources for one written by hand.

mod common;

use std::fs;

/// What only `Modal` writes.
const BY_HAND: [&str; 4] = [
    "modal-backdrop",
    r#"class: "modal "#,
    r#"class: "modal""#,
    "aria_modal",
];

/// The files that may: the component, and a site's request, not moved yet.
const MAY: [&str; 2] = [
    "app-ui-kit/src/ui/modal.rs",
    "app-desktop/src/ui/bridge/mod.rs",
];

#[test]
fn every_dialog_is_a_modal() {
    let mut by_hand = Vec::new();
    let mut found = [false; MAY.len()];
    for path in common::app_sources() {
        let file = path.to_string_lossy().replace('\\', "/");
        let source = fs::read_to_string(&path).unwrap();
        for (n, line) in source.lines().enumerate() {
            let line = line.trim_start();
            if line.starts_with("//") || !BY_HAND.iter().any(|mark| line.contains(mark)) {
                continue;
            }
            match MAY.iter().position(|may| file.ends_with(may)) {
                Some(at) => found[at] = true,
                None => by_hand.push(format!("{file}:{}: use `Modal`", n + 1)),
            }
        }
    }
    assert!(by_hand.is_empty(), "{}", by_hand.join("\n"));
    for (may, found) in MAY.iter().zip(found) {
        assert!(found, "{may} writes no dialog by hand: take it out of MAY");
    }
}

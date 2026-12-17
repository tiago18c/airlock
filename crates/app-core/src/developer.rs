//! Developer settings: what Settings offers under "Developer" only in an
//! app started with `AIRLOCK_DEVELOPER_SETTINGS` set.
//!
//! What is there can make the app say something false: "IDLs from" explains
//! transactions with another network's IDLs (`IdlStore::view_borrowing`).
//! So the variable is the switch for the section and for everything in it:
//! a choice made there is kept in `workspace.json`, and an app started
//! without the variable neither shows it nor reads it
//! ([`crate::slices::settings_from`]).
//!
//! Airlock Offline has none: it has no node, and its Settings already say
//! which network transactions are read for. A browser has no environment,
//! so the web app has none either.

use crate::storage::{app_dirs, AppDirs};

/// The variable that turns developer settings on:
/// `AIRLOCK_DEVELOPER_SETTINGS`.
pub fn settings_env_var() -> String {
    AppDirs::ONLINE.env_var("DEVELOPER_SETTINGS")
}

/// Whether this app was started with developer settings on. Read from the
/// environment each time: it does not change while the app runs.
pub fn settings_on() -> bool {
    app_dirs() == AppDirs::ONLINE && turned_on(variable().as_deref())
}

#[cfg(not(target_arch = "wasm32"))]
fn variable() -> Option<String> {
    std::env::var(settings_env_var()).ok()
}

#[cfg(target_arch = "wasm32")]
fn variable() -> Option<String> {
    None
}

/// Any value turns them on but an empty one, `0` and `false`.
fn turned_on(value: Option<&str>) -> bool {
    let value = value.unwrap_or_default().trim();
    !(value.is_empty() || value == "0" || value.eq_ignore_ascii_case("false"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn developer_settings_are_off_unless_the_variable_says_otherwise() {
        assert_eq!(settings_env_var(), "AIRLOCK_DEVELOPER_SETTINGS");
        for off in [
            None,
            Some(""),
            Some("  "),
            Some("0"),
            Some("false"),
            Some("FALSE"),
        ] {
            assert!(!turned_on(off), "{off:?}");
        }
        for on in ["1", "true", "yes", "on", "devnet"] {
            assert!(turned_on(Some(on)), "{on}");
        }
    }
}

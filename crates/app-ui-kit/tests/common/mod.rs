//! What the tests that read the screens' sources share.

use std::fs;
use std::path::{Path, PathBuf};

/// Every Rust source of the app crates and the shells.
pub fn app_sources() -> Vec<PathBuf> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    for entry in fs::read_dir(crates).unwrap() {
        let dir = entry.unwrap().path();
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        if name.starts_with("app-") {
            sources(&dir.join("src"), &mut files);
        }
    }
    sources(&crates.parent().unwrap().join("apps"), &mut files);
    assert!(files.len() > 50, "found {} source files", files.len());
    files
}

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            let name = path.file_name().unwrap().to_string_lossy();
            if name != "target" && name != "android" && !name.starts_with('.') {
                sources(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

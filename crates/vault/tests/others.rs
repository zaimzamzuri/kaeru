//! A vault never depends on Kaeru: one that Cryptomator has made opens here, and the other way round.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use vault::moves::{Show, Taken, add, take};
use vault::tree::Vault;

const WORD: &str = "Grüner Frosch 🐸 1";

fn tree(at: &Path) -> BTreeMap<String, Vec<u8>> {
    let (mut out, mut todo) = (BTreeMap::new(), vec![at.to_path_buf()]);
    while let Some(folder) = todo.pop() {
        for path in fs::read_dir(folder).unwrap().map(|e| e.unwrap().path()) {
            let name = platform::composed(&path.strip_prefix(at).unwrap().to_string_lossy()).replace('\\', "/");
            if path.is_dir() {
                out.insert(name, b"/".to_vec());
                todo.push(path);
            } else {
                out.insert(name, fs::read(&path).unwrap());
            }
        }
    }
    out
}

fn same(vault: &Path, clear: &Path) {
    let out = tempfile::tempdir().unwrap();
    let vault = Vault::open(vault, WORD).unwrap().expect("the password fits");
    assert_eq!(vault.list("").unwrap().strange, 0);
    let came = take(&vault, &[], out.path(), Taken::Both, &Show::default()).unwrap();
    assert_eq!((came.failed, came.named), (0, vec![]));
    let (mut theirs, ours) = (tree(clear), tree(out.path()));
    // Git does not keep a folder with nothing in it.
    theirs.insert("nothing in it".into(), b"/".to_vec());
    assert_eq!(theirs.keys().collect::<Vec<_>>(), ours.keys().collect::<Vec<_>>());
    assert!(theirs == ours);
}

/// Made with Cryptomator's own program, version 0.7.1, and what went in beside it.
#[test]
fn cryptomators_own_opens_here() {
    // Another computer may have built this program.
    let own = std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR").into());
    let at = PathBuf::from(own).join("tests/cryptomator");
    same(&at.join("vault"), &at.join("clear"));
}

/// `KAERU_OTHERS=folder`: makes the vault `ours` of what is in `clear`, for another program to open. If there is one with the
/// name `theirs`, it is opened and compared. The scripts of the test box do that.
#[test]
fn with_another_program() {
    let Some(room) = std::env::var_os("KAERU_OTHERS").map(PathBuf::from) else { return };
    let (clear, ours, theirs) = (room.join("clear"), room.join("ours"), room.join("theirs"));
    if !ours.exists() {
        let vault = Vault::new(&ours, WORD).unwrap();
        let all: Vec<PathBuf> = fs::read_dir(&clear).unwrap().map(|e| e.unwrap().path()).collect();
        let came = add(&vault, &all, "", Taken::Both, false, &Show::default()).unwrap();
        assert_eq!(came.failed, 0, "{:?}", came.named);
        same(&ours, &clear);
    }
    if theirs.exists() {
        same(&theirs, &clear);
    }
}

//! The program ends in the middle of its work, at every place where that could do harm. Afterwards everything is as it was before
//! that step or as it should be after it, and nothing half is ever seen.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use vault::moves::stamp_of;
use vault::tree::{Kind, Vault};

const WORD: &str = "a flat green frog";

fn long(n: u8) -> String {
    format!("{}{n}", "a name that is longer than others ".repeat(6))
}

fn put(vault: &Vault, path: &str, data: &str) {
    vault.put(path, &mut data.as_bytes(), &stamp_of(data.len() as u64, 1 << 57), true, |_| true).unwrap();
}

/// What is done in one go. Each step is checked on its own.
fn step(vault: &Vault, name: &str) {
    match name {
        "new" => put(vault, "new", "new"),
        "new long" => put(vault, &long(9), "new"),
        "replace" => put(vault, "file", "better"),
        "replace long" => put(vault, &long(1), "better"),
        "folder" => vault.make_folder("made").unwrap(),
        "folder long" => vault.make_folder(&long(9)).unwrap(),
        "remove" => vault.remove("folder", &mut |_| true).unwrap(),
        renames => {
            let (from, to) = renames.split_once(" to ").unwrap();
            let name = |n: &str| n.strip_prefix("long ").map_or(n.to_string(), |n| long(n.parse().unwrap()));
            vault.rename(&name(from), &name(to)).unwrap();
        }
    }
}

/// Not a test of its own: this is the program that is made to crash.
#[test]
fn as_the_program() {
    let (Ok(at), Ok(name)) = (std::env::var("KAERU_LAB"), std::env::var("KAERU_STEP")) else { return };
    step(&Vault::open(Path::new(&at), WORD).unwrap().unwrap(), &name);
}

fn all(vault: &Vault) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let see = &mut |path: &str, node: &vault::tree::Node| {
        let mut data = Vec::new();
        if node.kind == Kind::File {
            vault.read_node(node)?.all(&mut data, |_| true)?;
        }
        out.insert(path.into(), String::from_utf8(data).unwrap());
        Ok(())
    };
    vault.walk("", see).unwrap();
    out
}

fn new(at: PathBuf) -> (PathBuf, Vault) {
    let vault = Vault::new(&at, WORD).unwrap();
    put(&vault, "file", "file");
    put(&vault, &long(1), "long");
    for folder in ["folder".to_string(), "folder/in it".into(), long(2)] {
        vault.make_folder(&folder).unwrap();
        put(&vault, &format!("{folder}/deep"), "deep");
    }
    (at, vault)
}

fn homes(at: &Path) -> usize {
    fs::read_dir(at.join("d")).unwrap().map(|d| fs::read_dir(d.unwrap().path()).unwrap().count()).sum()
}

#[test]
fn everything_is_as_before_or_as_after() {
    let dir = tempfile::tempdir().unwrap();
    let steps = [
        ("new", "vault-part"),
        ("new long", "vault-part"),
        ("new long", "vault-long"),
        ("replace", "vault-part"),
        ("replace long", "vault-part"),
        ("replace long", "vault-long"),
        ("folder", "vault-folder"),
        ("folder long", "vault-folder"),
        ("folder long", "vault-long"),
        ("file to other", "vault-renamed"),
        ("file to long 9", "vault-long"),
        ("file to long 9", "vault-renamed"),
        ("long 1 to long 9", "vault-long"),
        ("long 1 to long 9", "vault-renamed"),
        ("long 1 to other", "vault-renamed"),
        ("folder to other", "vault-renamed"),
        ("folder to long 9", "vault-long"),
        ("folder to long 9", "vault-renamed"),
        ("long 2 to long 9", "vault-long"),
        ("long 2 to other", "vault-renamed"),
        ("remove", "vault-remove"),
    ];
    for (n, (name, place)) in steps.into_iter().enumerate() {
        let what = format!("{name}, {place}");
        // The same without a crash.
        let (_, other) = new(dir.path().join(format!("{n} whole")));
        let before = all(&other);
        step(&other, name);
        let after = all(&other);
        assert_ne!(before, after);

        let (at, vault) = new(dir.path().join(n.to_string()));
        drop(vault);
        let mut child = Command::new(std::env::current_exe().unwrap());
        child.args(["--exact", "as_the_program", "--nocapture"]);
        child.env("KAERU_LAB", &at).env("KAERU_STEP", name).env("KAERU_BREAK", place);
        let out = child.output().unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && said.contains("break: "), "{what}: it did not crash there: {said}");

        let vault = Vault::open(&at, WORD).unwrap().unwrap();
        if name == "remove" {
            // What was in it is gone already, and the rest goes with the next try.
            assert!(vault.find("folder").unwrap().is_some() && vault.find("file").unwrap().is_some());
        } else {
            let now = all(&vault);
            assert!(now == before || now == after, "{what}: {:?}", now.keys());
            assert_eq!(vault.list("").unwrap().strange, 0, "{what}");
            if now == after {
                continue;
            }
        }
        step(&vault, name);
        assert_eq!(all(&vault), after, "{what}");
        // Only what was begun when it crashed may be left, until it is a day old.
        assert!(homes(&at) - homes(&dir.path().join(format!("{n} whole"))) <= 1, "{what}");
        drop(vault);
        let old = ((platform::now() - 2 * 24 * 3_600_000 + 11_644_473_600_000) * 10_000) as u64;
        for entry in fs::read_dir(at.join(".kaeru/parts")).into_iter().flatten().flatten() {
            platform::set_folder_times(&entry.path(), &stamp_of(0, old)).unwrap();
        }
        Vault::open(&at, WORD).unwrap().unwrap();
        assert_eq!(homes(&at), homes(&dir.path().join(format!("{n} whole"))), "{what}");
        assert!(!at.join(".kaeru").exists(), "{what}");
    }
}

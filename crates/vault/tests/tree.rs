//! Whole vaults in a folder: what goes in comes out, whatever it is called and wherever it lies.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use vault::moves::{Show, Taken, add, stamp_of, take, taken};
use vault::tree::{Kind, Trouble, Vault};

const WORD: &str = "a flat green frog";

fn new(at: &Path) -> Vault {
    Vault::new(at, WORD).unwrap()
}

fn put(vault: &Vault, path: &str, data: &[u8]) {
    vault.put(path, &mut &data[..], &stamp_of(data.len() as u64, 133_000_000_000_000_000), false, |_| true).unwrap();
}

fn get(vault: &Vault, path: &str) -> Vec<u8> {
    let mut out = Vec::new();
    vault.read(path).unwrap().0.all(&mut out, |_| true).unwrap();
    out
}

/// Everything in it, by its path. A folder has nothing in it.
fn all(vault: &Vault) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    vault
        .walk("", &mut |path, node| {
            out.insert(path.into(), if node.kind == Kind::File { get(vault, path) } else { b"/".to_vec() });
            Ok(())
        })
        .unwrap();
    out
}

fn files(at: &Path) -> Vec<PathBuf> {
    let (mut out, mut todo) = (Vec::new(), vec![at.to_path_buf()]);
    while let Some(folder) = todo.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() { todo.push(path) } else { out.push(path) }
        }
    }
    out
}

#[test]
fn what_goes_in_comes_out() {
    let room = tempfile::tempdir().unwrap();
    let at = room.path().join("My vault");
    let vault = new(&at);
    let long = format!("{} – ähnlich.txt", "a very long name ".repeat(12));
    vault.make_folder("Letters").unwrap();
    vault.make_folder("Letters/2026").unwrap();
    vault.make_folder(&format!("Letters/{}", &long[..200])).unwrap();
    put(&vault, "note.txt", b"hello");
    put(&vault, "Letters/empty", b"");
    put(&vault, "Letters/2026/日本語 🐸.txt", b"frog");
    put(&vault, &format!("Letters/{long}"), b"long");
    put(&vault, &format!("Letters/{}/in it", &long[..200]), &vec![7; 100_000]);
    let was = all(&vault);
    assert_eq!(was.len(), 8);
    drop(vault);

    // Nothing of it can be read from outside.
    for file in files(&at).iter().filter(|f| !f.ends_with("Read me.txt")) {
        let data = fs::read(file).unwrap();
        let name = file.strip_prefix(&at).unwrap().to_string_lossy().into_owned();
        for word in ["note", "Letters", "2026", "hello", "frog", "long"] {
            assert!(!name.contains(word), "{name}");
            assert!(!data.windows(word.len()).any(|w| w == word.as_bytes()), "{name}");
        }
    }
    assert!(Vault::open(&at, "a flat green toad").unwrap().is_none());
    let vault = Vault::open(&at, WORD).unwrap().unwrap();
    assert_eq!(all(&vault), was);
    assert_eq!(vault.find("note.txt").unwrap().unwrap().modified, 133_000_000_000_000_000);
    assert_eq!(vault.find("nothing").unwrap(), None);
    assert!(matches!(vault.make_folder("Letters"), Err(Trouble::Other(_))));
    assert!(matches!(vault.put("note.txt", &mut &b""[..], &stamp_of(0, 1), false, |_| true), Err(Trouble::Other(_))));
    assert_eq!(get(&vault, "note.txt"), b"hello");
    assert!(!at.join(".kaeru").exists());
}

#[test]
fn renamed_moved_and_removed() {
    let room = tempfile::tempdir().unwrap();
    let vault = new(&room.path().join("v"));
    let long = |n: u8| format!("{}{n}", "a name that is longer than others ".repeat(6));
    for folder in ["a", "a/b", "a/b/c", "z"] {
        vault.make_folder(folder).unwrap();
    }
    put(&vault, "a/b/c/deep", b"deep");
    put(&vault, "f", b"f");
    // Short to long, long to long, long to short, for a file and for a folder.
    for (from, to) in [("f".into(), long(1)), (long(1), long(2)), (long(2), "z/f".into())] {
        vault.rename(&from, &to).unwrap();
        assert!(vault.find(&from).unwrap().is_none());
        assert_eq!(get(&vault, &to), b"f");
    }
    for (from, to) in [("a".into(), long(3)), (long(3), long(4)), (long(4), "z/a".into())] {
        assert_eq!(get(&vault, &format!("{from}/b/c/deep")), b"deep");
        vault.rename(&from, &to).unwrap();
        assert!(vault.find(&from).unwrap().is_none());
        assert_eq!(get(&vault, &format!("{to}/b/c/deep")), b"deep");
    }
    assert!(vault.rename("z", "z/a/z").is_err() && vault.rename("z/a", "z/f").is_err());
    assert_eq!(all(&vault).keys().collect::<Vec<_>>(), ["z", "z/a", "z/a/b", "z/a/b/c", "z/a/b/c/deep", "z/f"]);
    let mut gone = 0;
    vault
        .remove("z", &mut |_| {
            gone += 1;
            true
        })
        .unwrap();
    assert_eq!((gone, all(&vault).len()), (6, 0));
    // Only the outer folder is left, with its own small file.
    assert_eq!(files(&room.path().join("v/d")).len(), 1);
}

#[test]
fn a_new_password_and_the_recovery_key() {
    let room = tempfile::tempdir().unwrap();
    let at = room.path().join("v");
    let vault = new(&at);
    put(&vault, "f", b"f");
    let key = vault.recovery();
    vault.password("another one").unwrap();
    drop(vault);
    assert!(Vault::open(&at, WORD).unwrap().is_none());
    assert_eq!(get(&Vault::open(&at, "another one").unwrap().unwrap(), "f"), b"f");
    // No spare file is left that the old password opens.
    let masters =
        fs::read_dir(&at).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with("master"));
    assert_eq!(masters.count(), 2);
    fs::remove_file(at.join("masterkey.cryptomator")).unwrap();
    assert!(Vault::open(&at, "another one").unwrap().is_some(), "the spare one is taken");
    for entry in fs::read_dir(&at).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".bkup")) {
        fs::remove_file(entry.path()).unwrap();
    }
    assert!(Vault::open(&at, "another one").is_err());
    let vault = Vault::open(&at, &key).unwrap().unwrap();
    vault.password("a third").unwrap();
    assert!(Vault::open(&at, "a third").unwrap().is_some());
}

#[test]
fn what_is_strange_is_counted_and_left_alone() {
    let room = tempfile::tempdir().unwrap();
    let at = room.path().join("v");
    let vault = new(&at);
    put(&vault, "f", b"first");
    let sealed = files(&at.join("d")).into_iter().find(|f| !f.ends_with("dirid.c9r")).unwrap();
    // What a sync does when two computers have changed the same file.
    let copy = sealed.with_file_name(format!("{} (2).c9r", sealed.file_stem().unwrap().to_string_lossy()));
    fs::copy(&sealed, &copy).unwrap();
    let list = vault.list("").unwrap();
    assert_eq!((list.nodes.len(), list.strange), (1, 1));
    // One that is damaged is named, and does not come out as something else.
    let mut data = fs::read(&sealed).unwrap();
    *data.last_mut().unwrap() ^= 1;
    fs::write(&sealed, data).unwrap();
    let out = room.path().join("out");
    let came = take(&vault, &[], &out, Taken::Both, &Show::default()).unwrap();
    assert_eq!((came.files, came.failed, came.named[0].0.as_str()), (0, 1, "f"));
    assert_eq!(files(&out), Vec::<PathBuf>::new());
    assert!(Vault::new(&at, WORD).is_err(), "never into a folder that has something in it");
}

#[test]
fn folders_go_in_and_come_out() {
    let room = tempfile::tempdir().unwrap();
    let (from, out) = (room.path().join("Trip"), room.path().join("out"));
    fs::create_dir_all(from.join("days/one")).unwrap();
    fs::create_dir(from.join("nothing in it")).unwrap();
    fs::write(from.join("plan.txt"), "plan").unwrap();
    fs::write(from.join("days/one/a.jpg"), vec![1; 3 << 20]).unwrap();
    let vault = new(&room.path().join("v"));
    vault.make_folder("Private").unwrap();
    let show = Show::default();
    let came = add(&vault, std::slice::from_ref(&from), "Private", Taken::Both, false, &show).unwrap();
    assert_eq!((came.files, came.bytes, came.failed), (2, (3 << 20) + 4, 0));
    assert_eq!(taken(&vault, &[from.clone(), "x".into()], "Private").unwrap(), ["Trip"]);
    let names = |v: &Vault| all(v).into_keys().filter(|p| p.contains("plan")).collect::<Vec<_>>();

    // Once more: beside it, over it, or not at all.
    add(&vault, std::slice::from_ref(&from), "Private", Taken::Both, false, &show).unwrap();
    assert_eq!(names(&vault), ["Private/Trip (2)/plan.txt", "Private/Trip/plan.txt"]);
    fs::write(from.join("plan.txt"), "a new plan").unwrap();
    let came = add(&vault, std::slice::from_ref(&from), "Private", Taken::Skip, false, &show).unwrap();
    assert_eq!((came.files, came.skipped), (0, 2));
    let came = add(&vault, std::slice::from_ref(&from), "Private", Taken::Replace, false, &show).unwrap();
    assert_eq!((came.files, names(&vault).len()), (2, 2));
    assert_eq!(get(&vault, "Private/Trip/plan.txt"), b"a new plan");

    let came = take(&vault, &["Private/Trip".into()], &out, Taken::Both, &show).unwrap();
    assert_eq!((came.files, came.failed), (2, 0));
    assert_eq!(fs::read(out.join("Trip/plan.txt")).unwrap(), b"a new plan");
    assert_eq!(fs::read(out.join("Trip/days/one/a.jpg")).unwrap(), vec![1; 3 << 20]);
    assert!(out.join("Trip/nothing in it").is_dir());
    let time = |p: PathBuf| platform::look(&p).unwrap().modified;
    assert_eq!(time(out.join("Trip/plan.txt")), time(from.join("plan.txt")));
    let came = take(&vault, &["Private/Trip/plan.txt".into()], &out.join("Trip"), Taken::Both, &show).unwrap();
    assert_eq!(came.files, 1);
    assert_eq!(fs::read(out.join("Trip/plan (2).txt")).unwrap(), b"a new plan");
}

#[test]
fn a_stop_leaves_nothing_half() {
    let room = tempfile::tempdir().unwrap();
    let at = room.path().join("v");
    let vault = new(&at);
    let mut n = 0;
    let end = vault.put("big", &mut std::io::repeat(3), &stamp_of(0, 1), false, |_| {
        n += 1;
        n < 5
    });
    assert_eq!(end, Err(Trouble::Stopped));
    assert_eq!((all(&vault).len(), files(&at.join("d")).len(), at.join(".kaeru").exists()), (0, 1, false));
}

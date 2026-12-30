//! Paths that come from another computer. One that could lead out of the shared folder is never used.

use std::path::{Path, PathBuf};

/// What Kaeru needs in a shared folder: its mark, unfinished files, and what was replaced or removed.
pub const OURS: &str = ".kaeru";

const DEVICES: [&str; 6] = ["con", "prn", "aux", "nul", "conin$", "conout$"];

/// Whether this can be the path of something below the shared folder.
pub fn is_sound(path: &str) -> bool {
    path.len() <= 32_000 && path.split('\\').all(is_name)
}

/// What Kaeru keeps for itself, and readable copies out of vaults, never go to another device.
pub fn is_ours(name: &str) -> bool {
    [OURS, platform::LENT].iter().any(|n| name.eq_ignore_ascii_case(n))
}

fn is_name(name: &str) -> bool {
    if name.is_empty() || name.encode_utf16().count() > 255 || name.ends_with(['.', ' ']) {
        return false;
    }
    if name.chars().any(|c| c < ' ' || r#"<>:"/\|?*"#.contains(c)) || is_ours(name) {
        return false;
    }
    // Windows opens a device for these, whatever comes after the point.
    let bare = name.split('.').next().unwrap_or_default().trim_end().to_lowercase();
    let numbered =
        |of: &str| bare.strip_prefix(of).is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n));
    !DEVICES.contains(&bare.as_str()) && !numbered("com") && !numbered("lpt")
}

/// By this two names are the same file.
pub fn key(path: &str) -> String {
    platform::composed(path).to_lowercase()
}

/// Where it lies here, for a path that is known to be sound.
pub fn at(root: &Path, path: &str) -> PathBuf {
    if path.is_empty() { root.into() } else { root.join(platform::from_told(path)) }
}

/// Where it lies here. An error if a folder on the way leads somewhere else.
pub fn below(root: &Path, path: &str) -> std::io::Result<PathBuf> {
    let refuse = |why: &str| Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, why));
    if !is_sound(path) {
        return refuse("the name is not allowed");
    }
    let mut at = root.to_path_buf();
    let mut names = path.split('\\').peekable();
    while let Some(name) = names.next() {
        at.push(name);
        if names.peek().is_some()
            && let Ok(meta) = std::fs::symlink_metadata(platform::long(&at))
            && platform::is_link(&meta)
        {
            return refuse("a link is in the way");
        }
    }
    Ok(at)
}

/// The name for a version that lost, next to the one that stays.
pub fn second(path: &str, computer: &str, at: &platform::Local) -> String {
    let (folder, name) = path.rsplit_once('\\').map_or(("", path), |(f, n)| (f, n));
    let (stem, ending) = match name.rfind('.').filter(|at| *at > 0) {
        Some(at) => name.split_at(at),
        None => (name, ""),
    };
    let computer: String = computer.chars().filter(|c| !r#"<>:"/\|?*"#.contains(*c) && *c >= ' ').take(30).collect();
    let when = format!("{:04}-{:02}-{:02} {:02}-{:02}-{:02}", at.year, at.month, at.day, at.hour, at.minute, at.second);
    let more = format!(" (conflict {when} on {})", computer.trim());
    // The whole name may have 255 letters.
    let room = 250usize.saturating_sub(more.chars().count() + ending.chars().count());
    let stem: String = stem.chars().take(room.max(1)).collect();
    let name = format!("{stem}{more}{ending}");
    if folder.is_empty() { name } else { format!("{folder}\\{name}") }
}

#[test]
fn which_paths_are_allowed() {
    for good in
        ["a.txt", r"a\b c\d.tar.gz", "ä ü 漢字.txt", "~$x", "comb.txt", "com10", "console", ".hidden", "a.kaeru"]
    {
        assert!(is_sound(good), "{good}");
    }
    let bad = [
        "",
        r"\a",
        r"a\",
        r"a\\b",
        r"..\a",
        r"a\..\b",
        ".",
        r"C:\a",
        "a:b",
        "a/b",
        "nul",
        "NUL.txt",
        r"a\com1.log",
        "lpt9",
        "a.",
        "a ",
        r"a.\b",
        "a?b",
        "a*",
        "a\nb",
        r".kaeru\old\x",
        r"x\.KAERU",
        "com¹",
    ];
    for bad in bad {
        assert!(!is_sound(bad), "{bad:?}");
    }
    assert!(!is_sound(&"x".repeat(256)) && is_sound(&"x".repeat(255)));
}

#[test]
fn one_name_written_in_two_ways() {
    assert_eq!(key("Ma\u{308}rz\\A.txt"), key("M\u{c4}RZ\\a.TXT"));
    assert_ne!(key("Marz"), key("M\u{e4}rz"));
}

#[test]
fn a_second_name() {
    let at = platform::Local { year: 2026, month: 12, day: 29, hour: 9, minute: 5, second: 7 };
    assert_eq!(second(r"a\b.tar.gz", "DESK/1", &at), r"a\b.tar (conflict 2026-12-29 09-05-07 on DESK1).gz");
    assert_eq!(second(".env", "PC", &at), ".env (conflict 2026-12-29 09-05-07 on PC)");
    let long = second(&format!("{}.txt", "x".repeat(251)), "PC", &at);
    assert!(is_sound(&long) && long.ends_with("on PC).txt"));
}

#[test]
fn a_link_does_not_lead_out() {
    let dir = tempfile::tempdir().unwrap();
    let (root, out) = (dir.path().join("root"), dir.path().join("out"));
    std::fs::create_dir_all(root.join("real")).unwrap();
    std::fs::create_dir(&out).unwrap();
    assert_eq!(below(&root, r"real\a.txt").unwrap(), root.join("real").join("a.txt"));
    // A junction needs no rights, unlike a symbolic link.
    #[cfg(windows)]
    {
        let made =
            std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(root.join("way")).arg(&out).output();
        assert!(made.unwrap().status.success());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&out, root.join("way")).unwrap();
    assert!(below(&root, r"way\a.txt").is_err());
    assert!(below(&root, r"..\out\a.txt").is_err());
}

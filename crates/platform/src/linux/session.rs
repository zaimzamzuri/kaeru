//! The user's session: their folders, and how this computer is called.

use super::true_path;
use crate::unix::{home, host_name};
use std::io;
use std::path::{Path, PathBuf};

/// Where Kaeru keeps its notes.
pub fn data_folder() -> io::Result<PathBuf> {
    let given = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
    let given = given.or_else(|| Some(home()?.join(".local/share")));
    given.map(|p| p.join("kaeru")).ok_or_else(|| io::Error::other("HOME is not set"))
}

/// The user's folder for downloads. In other languages it has another name, and this file says which.
pub fn downloads() -> Option<PathBuf> {
    let home = home()?;
    let said = std::fs::read_to_string(home.join(".config/user-dirs.dirs")).unwrap_or_default();
    Some(named(&said, &home).unwrap_or_else(|| home.join("Downloads")))
}

fn named(said: &str, home: &Path) -> Option<PathBuf> {
    let line = said.lines().find_map(|l| l.trim().strip_prefix("XDG_DOWNLOAD_DIR="))?.trim_matches('"');
    let path = line.strip_prefix("$HOME/").map_or_else(|| PathBuf::from(line), |rest| home.join(rest));
    path.is_absolute().then_some(path)
}

/// Whether this runs in a container of Docker or Podman, which has a network of its own.
pub fn in_container() -> bool {
    Path::new("/.dockerenv").exists() || Path::new("/run/.containerenv").exists()
}

/// How this computer calls itself.
pub fn computer() -> String {
    host_name()
}

/// The system, its programs or everything of the user is in there. Nobody wants such a folder on another computer.
pub fn holds_the_system(path: &Path) -> bool {
    let of_system = [
        "/bin",
        "/boot",
        "/dev",
        "/etc",
        "/lib",
        "/lib32",
        "/lib64",
        "/proc",
        "/run",
        "/sbin",
        "/sys",
        "/usr",
        "/var/cache",
        "/var/lib/dpkg",
        "/var/lib/rpm",
        "/var/lib/pacman",
        "/var/run",
    ];
    // Many desktops put a stick there.
    if path.starts_with("/run/media") && path.components().count() > 4 {
        return false;
    }
    let whole = home().map(|h| true_path(&h).unwrap_or(h)).is_some_and(|h| h.starts_with(path));
    whole || of_system.iter().map(Path::new).any(|s| path.starts_with(s) || s.starts_with(path))
}

/// The program that keeps this folder the same on several computers already, if one does.
pub fn cloud(path: &Path) -> Option<String> {
    let home = home()?;
    // Dropbox is the only one that says where its folder is.
    let said = std::fs::read_to_string(home.join(".dropbox/info.json")).unwrap_or_default();
    let mine = said.split("\"path\": \"").skip(1).filter_map(|rest| rest.split('"').next());
    mine.map(Path::new).any(|p| p.is_absolute() && path.starts_with(p)).then(|| "Dropbox".into())
}

/// Only Windows is asked for this so far.
pub fn is_metered() -> bool {
    false
}

/// No plug, and so every byte takes something of the battery.
pub fn on_battery() -> bool {
    let all = std::fs::read_dir("/sys/class/power_supply").into_iter().flatten().flatten();
    let says = |at: &std::path::Path, what: &str| {
        std::fs::read_to_string(at.join(what)).is_ok_and(|text| text.trim() == "Discharging")
    };
    // The battery of a mouse is one of a device.
    let own = |at: &std::path::Path| std::fs::read_to_string(at.join("scope")).map_or(true, |s| s.trim() != "Device");
    all.map(|one| one.path()).any(|at| own(&at) && at.join("capacity").exists() && says(&at, "status"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_that_are_not_shared() {
        let home = true_path(&home().unwrap()).unwrap();
        for bad in ["/", "/usr/local", "/etc/ssh", "/var", "/run/media", "/run/media/me", "/dev/shm"] {
            assert!(holds_the_system(Path::new(bad)), "{bad}");
        }
        assert!(holds_the_system(&home));
        for good in
            [&home.join("Photos"), Path::new("/data"), Path::new("/srv/files"), Path::new("/run/media/me/STICK")]
        {
            assert!(!holds_the_system(good) && cloud(good).is_none(), "{}", good.display());
        }
    }

    #[test]
    fn where_downloads_go() {
        let said = "# made by a program\nXDG_DESKTOP_DIR=\"$HOME/Tisch\"\nXDG_DOWNLOAD_DIR=\"$HOME/Heruntergeladen\"\n";
        assert_eq!(named(said, Path::new("/home/me")).unwrap(), Path::new("/home/me/Heruntergeladen"));
        assert_eq!(named("XDG_DOWNLOAD_DIR=\"/data/in\"", Path::new("/home/me")).unwrap(), Path::new("/data/in"));
        assert_eq!(named("", Path::new("/home/me")), None);
    }
}

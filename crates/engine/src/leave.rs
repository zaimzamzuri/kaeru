//! What a backup, or folders in step, leave out.

/// Names and places that are left out. `*` stands for any letters, `?` for one.
#[derive(Debug, Clone, Default)]
pub struct Leave {
    /// Compared with the name of each file and folder.
    names: Vec<String>,
    /// Compared with the whole path.
    paths: Vec<String>,
}

/// What nobody misses: files that programs make for themselves while they run, and how the Finder shows a folder.
pub fn usual() -> Vec<String> {
    ["~$*", "*.tmp", "Thumbs.db", ".DS_Store"].map(String::from).into()
}

impl Leave {
    pub fn new(list: &[String]) -> Leave {
        let mut out = Leave::default();
        for one in list {
            let one = one.trim().replace('/', "\\").to_lowercase();
            // A whole path begins with its drive on Windows, and with a slash elsewhere.
            let whole = one.contains(':') || (!cfg!(windows) && one.starts_with('\\'));
            let one = one.trim_matches('\\');
            match one {
                "" => {}
                _ if whole && one.contains(':') => out.paths.push(one.into()),
                _ if whole => out.paths.push(format!("\\{one}")),
                // A part of a path: wherever it is found.
                _ if one.contains('\\') => out.paths.push(format!("*\\{one}")),
                _ => out.names.push(one.into()),
            }
        }
        out
    }

    /// `path` is where it is on this PC, with its name.
    pub fn takes(&self, path: &std::path::Path) -> bool {
        // Readable copies out of vaults never go anywhere by themselves.
        if path.file_name().is_some_and(|n| n == platform::LENT) {
            return true;
        }
        if self.names.is_empty() && self.paths.is_empty() {
            return false;
        }
        let whole = platform::composed(&path.to_string_lossy()).replace('/', "\\").to_lowercase();
        let name = whole.rsplit('\\').next().unwrap_or(&whole);
        self.names.iter().any(|p| like(name, p)) || self.paths.iter().any(|p| like(&whole, p))
    }
}

/// Whether a text is what a pattern describes. Both have small letters only.
fn like(text: &str, pattern: &str) -> bool {
    let (text, pattern): (Vec<char>, Vec<char>) = (text.chars().collect(), pattern.chars().collect());
    let (mut t, mut p) = (0, 0);
    // Where the last star was, and how much of the text it has taken.
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, t));
                p += 1;
            }
            Some(c) if *c == '?' || *c == text[t] => (t, p) = (t + 1, p + 1),
            _ => match star {
                Some((at, taken)) => {
                    star = Some((at, taken + 1));
                    (p, t) = (at + 1, taken + 1);
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn names_and_places() {
        let list = ["~$*", "*.TMP", "node_modules", "work/build", r"C:\Users\me\big", "a?c.txt", "  "];
        let leave = Leave::new(&list.map(String::from));
        for (path, out) in [
            (r"C:\x\~$letter.docx", true),
            (r"C:\x\a.tmp", true),
            (r"C:\x\a.tmp.txt", false),
            (r"C:\x\Node_Modules", true),
            (r"C:\x\my node_modules", false),
            (r"D:\old\work\build", true),
            (r"D:\old\network\build", false),
            (r"c:\users\ME\big", true),
            (r"C:\Users\me\bigger", false),
            (r"C:\x\abc.txt", true),
            (r"C:\x\ac.txt", false),
        ] {
            assert_eq!(leave.takes(Path::new(path)), out, "{path}");
        }
        assert!(!Leave::new(&[]).takes(Path::new(r"C:\x")));
        if !cfg!(windows) {
            let leave = Leave::new(&["/Users/me/big", "node_modules", "work/build"].map(String::from));
            for (path, out) in [
                ("/Users/me/Big", true),
                ("/old/Users/me/big", false),
                ("/x/node_modules", true),
                ("/x/work/build", true),
                ("/x/network/build", false),
            ] {
                assert_eq!(leave.takes(Path::new(path)), out, "{path}");
            }
        }
    }
}

//! Saving a received file.
//!
//! The device on the other end picks the file's name (YMODEM, ZMODEM), so the
//! name is untrusted: it must not reach outside the folder the user chose, nor
//! replace anything already in it (gh #361).

use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::Path;

/// Longest name kept, in bytes. File systems allow 255; the rest leaves room
/// for the number [`save`] may add.
const MAX_NAME_LEN: usize = 200;

/// A plain file name made from `name`, or `None` if nothing usable is left.
///
/// The rules are the same on every platform, and Windows' are the strictest: a
/// folder may be on a shared or removable drive, and a name that is harmless
/// here can be a path or a device there.
fn safe_file_name(name: &str) -> Option<String> {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let cleaned: String = last
        .chars()
        .map(|c| match c {
            // A colon is a drive prefix ("C:x") or a hidden stream ("x:y").
            ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    // Leading dots would hide the file, or make it one a shell runs. Windows
    // drops trailing dots and spaces, so "x." would be a second name for "x".
    let trimmed = cleaned
        .trim_start_matches(|c: char| c == '.' || c.is_whitespace())
        .trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    if trimmed.is_empty() {
        return None;
    }

    let mut name = trimmed.to_string();
    if is_windows_device(&name) {
        name.insert(0, '_');
    }
    if name.len() > MAX_NAME_LEN {
        // Shorten the stem and keep the extension, unless that is the long part.
        let ext = match name.rfind('.') {
            Some(dot) if name.len() - dot <= 20 => name.split_off(dot),
            _ => String::new(),
        };
        let mut end = MAX_NAME_LEN - ext.len();
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        name.truncate(end);
        // The cut may leave a dot or space at the end again.
        name.truncate(
            name.trim_end_matches(|c: char| c == '.' || c.is_whitespace())
                .len(),
        );
        name.push_str(&ext);
    }
    Some(name)
}

/// Whether Windows opens a device rather than a file for `name`. It ignores
/// case and everything after the first dot: "nul.txt" is the null device.
fn is_windows_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let stem = stem.to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    match stem.strip_prefix("COM").or(stem.strip_prefix("LPT")) {
        Some(port) => {
            let mut chars = port.chars();
            matches!(chars.next(), Some('0'..='9' | '¹' | '²' | '³')) && chars.next().is_none()
        }
        None => false,
    }
}

/// `name` for the first attempt, then "name (1).ext", "name (2).ext", …
fn numbered(name: &str, n: u32) -> String {
    if n == 0 {
        return name.to_string();
    }
    match name.rfind('.') {
        Some(dot) => format!("{} ({n}){}", &name[..dot], &name[dot..]),
        None => format!("{name} ({n})"),
    }
}

/// Write `data` into `dir` under the name the sender gave, made safe, or under
/// `fallback` if there is nothing usable in it. An existing file is never
/// replaced: the new one gets a number. Returns the name used.
pub fn save(dir: &Path, name: &str, fallback: &str, data: &[u8]) -> Result<String, String> {
    let name = safe_file_name(name).unwrap_or_else(|| fallback.to_string());
    let mut n = 0;
    loop {
        let candidate = numbered(&name, n);
        let path = dir.join(&candidate);
        let failed = |e: std::io::Error| format!("Failed to write {}: {e}", path.display());
        // `create_new` checks and creates in one step, and does not follow a
        // link that is already there under this name.
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                return match file.write_all(data) {
                    Ok(()) => Ok(candidate),
                    Err(e) => {
                        drop(file);
                        let _ = std::fs::remove_file(&path);
                        Err(failed(e))
                    }
                };
            }
            // Windows reports an existing folder as "access denied".
            Err(e) if e.kind() == ErrorKind::AlreadyExists || path.is_dir() => n += 1,
            Err(e) => return Err(failed(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_rng::check;
    use tempfile::TempDir;

    /// A download folder inside a folder the sender must not reach.
    fn folders() -> (TempDir, std::path::PathBuf) {
        let outer = tempfile::tempdir().unwrap();
        let dir = outer.path().join("downloads");
        std::fs::create_dir(&dir).unwrap();
        (outer, dir)
    }

    #[test]
    fn names_are_reduced_to_a_plain_file_name() {
        for (sent, kept) in [
            ("firmware.bin", Some("firmware.bin")),
            ("notes v1.2 é日本.txt", Some("notes v1.2 é日本.txt")),
            // Paths: only the last part.
            ("../evil.sh", Some("evil.sh")),
            ("../../../etc/passwd", Some("passwd")),
            ("/etc/passwd", Some("passwd")),
            ("dir/file.txt", Some("file.txt")),
            ("..\\..\\evil.exe", Some("evil.exe")),
            ("C:\\Windows\\evil.dll", Some("evil.dll")),
            ("\\\\server\\share\\x.txt", Some("x.txt")),
            ("a/..\\b", Some("b")),
            // Drive-relative path and alternate data stream.
            ("C:evil.txt", Some("C_evil.txt")),
            ("report.txt:hidden", Some("report.txt_hidden")),
            // Characters Windows refuses, and terminal escapes.
            ("a*b?c\"d<e>f|g", Some("a_b_c_d_e_f_g")),
            ("a\u{1b}[31m\nb", Some("a_[31m_b")),
            // Hidden files; names Windows would shorten into another one.
            (".zshenv", Some("zshenv")),
            ("..\u{a0}.profile", Some("profile")),
            ("file.txt. . ", Some("file.txt")),
            // Devices.
            ("CON", Some("_CON")),
            ("nul.txt", Some("_nul.txt")),
            ("aux .c", Some("_aux .c")),
            ("com1.log", Some("_com1.log")),
            ("LPT¹", Some("_LPT¹")),
            ("console.log", Some("console.log")),
            ("com10.log", Some("com10.log")),
            // Nothing left.
            ("", None),
            (".", None),
            ("..", None),
            ("dir/", None),
            ("../..", None),
            (". . .", None),
        ] {
            assert_eq!(safe_file_name(sent).as_deref(), kept, "{sent:?}");
        }
    }

    #[test]
    fn long_names_are_shortened_but_keep_their_extension() {
        let name = safe_file_name(&format!("{}.bin", "é".repeat(300))).unwrap();
        assert!(name.len() <= MAX_NAME_LEN && name.ends_with("é.bin"));
        let name = safe_file_name(&format!("a.{}", "x".repeat(300))).unwrap();
        assert_eq!(name.len(), MAX_NAME_LEN);
        // Cut right after a dot, which Windows would drop from the name.
        let name = safe_file_name(&format!("{}.{0}", "x".repeat(MAX_NAME_LEN - 1))).unwrap();
        assert_eq!(name, "x".repeat(MAX_NAME_LEN - 1));
    }

    #[test]
    fn a_hostile_name_stays_in_the_folder() {
        let (outer, dir) = folders();
        let absolute = outer.path().join("absolute.txt");
        for name in [
            "../up.txt",
            "..\\up.txt",
            absolute.to_str().unwrap(),
            "C:\\up.txt",
            "..",
            "/",
        ] {
            save(&dir, name, "received.bin", b"x").unwrap();
        }
        assert_eq!(std::fs::read_dir(outer.path()).unwrap().count(), 1);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 6);
    }

    #[test]
    fn an_existing_file_is_kept() {
        let (_outer, dir) = folders();
        std::fs::write(dir.join("log.txt"), b"mine").unwrap();
        std::fs::create_dir(dir.join("log (1).txt")).unwrap();

        assert_eq!(save(&dir, "log.txt", "f", b"new").unwrap(), "log (2).txt");
        assert_eq!(std::fs::read(dir.join("log.txt")).unwrap(), b"mine");
        assert_eq!(std::fs::read(dir.join("log (2).txt")).unwrap(), b"new");

        assert_eq!(save(&dir, "Makefile", "f", b"").unwrap(), "Makefile");
        assert_eq!(save(&dir, "Makefile", "f", b"").unwrap(), "Makefile (1)");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_the_folder_is_not_followed() {
        let (outer, dir) = folders();
        let target = outer.path().join("target");
        std::os::unix::fs::symlink(&target, dir.join("log.txt")).unwrap();
        assert_eq!(save(&dir, "log.txt", "f", b"new").unwrap(), "log (1).txt");
        assert!(!target.exists());
    }

    #[test]
    fn a_missing_folder_is_an_error() {
        let (_outer, dir) = folders();
        let err = save(&dir.join("gone"), "a", "f", b"x").unwrap_err();
        assert!(err.contains("Failed to write"), "{err}");
    }

    /// Whatever the sender calls it, one file appears in the folder under the
    /// name `save` returns, and nothing appears beside the folder.
    #[test]
    fn prop_any_name_lands_in_the_folder() {
        check("prop_any_name_lands_in_the_folder", 300, |rng| {
            let pieces = [
                "..", ".", "/", "\\", ":", "C:", "~", "a", "NUL", "é", " ", "\0", "\n", "$HOME",
                ".txt",
            ];
            let name: String = (0..rng.range(0, 12)).map(|_| *rng.pick(&pieces)).collect();
            let (outer, dir) = folders();
            let saved = save(&dir, &name, "received.bin", b"data").unwrap();
            let entries: Vec<_> = std::fs::read_dir(&dir)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            assert_eq!(entries, [saved], "{name:?}");
            assert_eq!(std::fs::read_dir(outer.path()).unwrap().count(), 1);
        });
    }
}

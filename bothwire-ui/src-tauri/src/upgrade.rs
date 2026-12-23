//! Coming from Binate, which Bothwire was called until gh #368.
//!
//! The first start of the app, the CLI or the MCP server copies Binate's config
//! directory to Bothwire's. The old directory is never changed, so an old build
//! keeps working and a failed copy loses nothing.
//!
//! The copy is made beside its destination and renamed into place, so the new
//! directory is either absent or complete, whoever else starts at that moment.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const OLD_DIR: &str = "binate";
const OLD_SOCKET_PREFIX: &str = "binate-";

/// Left in a config directory that was made because the copy failed. The next
/// start then tries again, instead of taking the directory for the real one.
const PENDING: &str = ".import-pending";

/// Copies under construction are `<this><uuid>`, beside the config directory.
const TEMP_PREFIX: &str = ".bothwire-import-";

/// Describes running processes, not preferences: the MCP server's list of
/// headless sessions, by pid, and its lock.
const RUNTIME_FILES: [&str; 2] = ["mcp-sessions.json", "mcp-sessions.lock"];

/// Set by tests to keep a process away from the real files and sockets.
const ISOLATION_VARS: [&str; 3] = [
    "BOTHWIRE_SETTINGS_FILE",
    "BOTHWIRE_MCP_REGISTRY",
    "BOTHWIRE_SOCKET_DIR",
];

/// What an import did, for the person who started the program.
#[derive(Debug, PartialEq)]
pub struct Report {
    pub text: String,
    /// Not what they expect to find: the copy failed or left files out, or it
    /// replaced what they saved after an earlier failure.
    pub needs_attention: bool,
}

/// Bring Binate's config directory over if there is one and Bothwire has none.
/// `None` when there was nothing to do.
///
/// Call it before reading or writing any config file. A process with one of
/// [`ISOLATION_VARS`] set never imports: the variable moves one file, but the
/// import would still write to the real config directory.
pub fn import_old_config() -> Option<Report> {
    if ISOLATION_VARS
        .iter()
        .any(|v| std::env::var_os(v).is_some_and(|v| !v.is_empty()))
    {
        return None;
    }
    let new = crate::config_dir::config_dir()?;
    let old = new.with_file_name(OLD_DIR);
    let app_running = || crate::ipc::LocalStream::connect(&crate::ipc::app_socket_path()).is_ok();
    import(&old, &new, &app_running, &|from, to| {
        fs::copy(from, to).map(drop)
    })
}

/// [`import_old_config`], with the report on stderr: stdout is the CLI's output
/// and the MCP server's protocol.
pub fn import_old_config_and_say_so() -> Option<Report> {
    let report = import_old_config()?;
    // Not `eprintln!`, which panics when nothing reads stderr.
    let _ = writeln!(io::stderr(), "{}", report.text);
    Some(report)
}

type CopyFile<'a> = &'a dyn Fn(&Path, &Path) -> io::Result<()>;

fn import(
    old: &Path,
    new: &Path,
    app_running: &dyn Fn() -> bool,
    copy_file: CopyFile,
) -> Option<Report> {
    let meta = fs::metadata(old).ok().filter(|m| m.is_dir())?;
    // `sudo bothwire` may keep the user's home. It would leave them a config
    // directory only root can write.
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: plain syscall.
        if meta.uid() != unsafe { libc::geteuid() } {
            return None;
        }
    }
    #[cfg(not(unix))]
    let _ = meta;
    // Someone may keep the directory elsewhere and link to it. The copy goes
    // where the link leads, so the link stays; never into the old directory.
    let linked;
    let new = if new.is_symlink() {
        let old = fs::canonicalize(old).ok()?;
        linked = fs::canonicalize(new).ok().filter(|t| !t.starts_with(old))?;
        &linked
    } else {
        new
    };
    // Before anything is looked at: another start may be moving `new` just now.
    // Whoever waited for it finds its copy.
    #[cfg(unix)]
    let _lock = lock(old);
    if is_settled(new) {
        return None;
    }
    // An app that started with defaults after a failed import writes them back
    // whole on its next save. Try again once it has quit.
    if new.join(PENDING).exists() && app_running() {
        return None;
    }

    match copy_into_place(old, new, copy_file) {
        Ok(None) => None,
        Ok(Some(done)) => {
            let mut text = format!(
                "Bothwire was called Binate. Copied your settings from {} to {}; the old folder \
                 is unchanged.",
                old.display(),
                new.display()
            );
            if let Some(kept) = &done.set_aside {
                text += &format!(
                    " An earlier attempt had failed; what Bothwire saved since then is in {}.",
                    kept.display()
                );
            }
            if !done.left_out.is_empty() {
                let names: Vec<_> = done
                    .left_out
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect();
                text += &format!(
                    " Not copied, because they are symbolic links: {}. Link or copy them yourself \
                     if you need them.",
                    names.join(", ")
                );
            }
            Some(Report {
                text,
                needs_attention: !done.left_out.is_empty() || done.set_aside.is_some(),
            })
        }
        // Another process got there first; its copy is as good as ours.
        Err(_) if is_settled(new) => None,
        Err(e) => {
            // Our own saves would otherwise create `new` and look like the real
            // thing next time.
            mark_pending(new);
            Some(Report {
                text: format!(
                    "Bothwire was called Binate, and your settings could not be copied from {} \
                     ({e}). Using the defaults for now; the next start tries again. The old \
                     folder is unchanged. To start fresh instead, rename it.",
                    old.display()
                ),
                needs_attention: true,
            })
        }
    }
}

/// One import at a time, until the file is dropped. Without it, two starts that
/// retry a failed import can each take the other's copy for what the failure
/// left. Locking the old directory itself needs no lock file and changes nothing
/// in it. A file system without locks goes without, as Windows does.
#[cfg(unix)]
fn lock(old: &Path) -> Option<fs::File> {
    use std::os::fd::AsRawFd;
    let dir = fs::File::open(old).ok()?;
    // SAFETY: flock on an owned, open fd.
    unsafe { libc::flock(dir.as_raw_fd(), libc::LOCK_EX) };
    Some(dir)
}

/// Make `new` with only [`PENDING`] in it, in one step: the rename fails if
/// another process has just put its copy there, which must not get the mark.
fn mark_pending(new: &Path) {
    let temp = temp_beside(new);
    let made = fs::create_dir(&temp)
        .and_then(|()| fs::write(temp.join(PENDING), ""))
        .and_then(|()| fs::rename(&temp, new));
    if made.is_err() {
        let _ = fs::remove_dir_all(&temp);
    }
}

fn temp_beside(new: &Path) -> PathBuf {
    new.with_file_name(format!("{TEMP_PREFIX}{}", uuid::Uuid::new_v4()))
}

/// `new` holds Bothwire's own config. An empty directory does not count, nor
/// one that a failed import left.
fn is_settled(new: &Path) -> bool {
    match fs::read_dir(new) {
        Ok(mut entries) => entries.next().is_some() && !new.join(PENDING).exists(),
        // Something else is there, or it cannot be read: leave it alone.
        Err(_) => new.symlink_metadata().is_ok(),
    }
}

struct Done {
    left_out: Vec<PathBuf>,
    set_aside: Option<PathBuf>,
}

/// `None` when `old` has nothing in it to copy. An empty `new` would only be
/// taken for a missing one at every start.
fn copy_into_place(old: &Path, new: &Path, copy_file: CopyFile) -> Result<Option<Done>, String> {
    let parent = new.parent().ok_or("no parent directory")?;
    let canonical_old = fs::canonicalize(old).map_err(|e| format!("{}: {e}", old.display()))?;
    let mut listing = Listing::default();
    list(old, &canonical_old, Path::new(""), &mut listing)?;
    if listing.is_empty() {
        return Ok(None);
    }
    let temp = temp_beside(new);
    let result = copy_tree(old, &canonical_old, new, &temp, &listing, copy_file).and_then(|()| {
        let set_aside = set_aside_pending(new)?;
        move_dir(&temp, new).map_err(|e| format!("{}: {e}", new.display()))?;
        Ok(Some(Done {
            left_out: listing.left_out,
            set_aside,
        }))
    });
    if result.is_err() {
        let _ = fs::remove_dir_all(&temp);
        return result;
    }
    // Copies that a killed process left. One that is still being made fails,
    // and its process then finds `new` in place.
    for entry in fs::read_dir(parent).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with(TEMP_PREFIX) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
    result
}

/// Windows does not move a directory while something has a file in it open, and
/// a virus scanner opens every new file.
fn move_dir(from: &Path, to: &Path) -> io::Result<()> {
    let tries = if cfg!(windows) { 20 } else { 0 };
    for _ in 0..tries {
        match fs::rename(from, to) {
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                std::thread::sleep(Duration::from_millis(50));
            }
            done => return done,
        }
    }
    fs::rename(from, to)
}

/// Clear `new` for the rename: nothing or an empty directory goes, and what was
/// saved after a failed import is kept beside it. Anything else is another
/// process's copy, and an error.
fn set_aside_pending(new: &Path) -> Result<Option<PathBuf>, String> {
    // Removes empty directories only.
    if fs::remove_dir(new).is_ok() || new.symlink_metadata().is_err() {
        return Ok(None);
    }
    let exists = || format!("{} already exists", new.display());
    if !new.join(PENDING).exists() {
        return Err(exists());
    }
    let kept = new.with_file_name(format!(
        "bothwire-before-import-{}",
        chrono::Local::now().format("%Y%m%d-%H%M%S%.3f")
    ));
    move_dir(new, &kept).map_err(|e| format!("{}: {e}", new.display()))?;
    if fs::remove_file(kept.join(PENDING)).is_err() {
        // Without a lock: another start retried too, and this is its copy.
        let _ = move_dir(&kept, new);
        return Err(exists());
    }
    // Only the mark was in it.
    if fs::remove_dir(&kept).is_ok() {
        return Ok(None);
    }
    Ok(Some(kept))
}

/// The files and directories to copy, as paths inside `old`.
#[derive(Default)]
struct Listing {
    dirs: Vec<PathBuf>,
    files: Vec<PathBuf>,
    left_out: Vec<PathBuf>,
}

impl Listing {
    /// `dirs` always has the directory itself.
    fn is_empty(&self) -> bool {
        self.dirs.len() <= 1 && self.files.is_empty() && self.left_out.is_empty()
    }
}

fn list(root: &Path, canonical_root: &Path, dir: &Path, out: &mut Listing) -> Result<(), String> {
    let at = |p: &Path, e: io::Error| format!("{}: {e}", p.display());
    let here = root.join(dir);
    out.dirs.push(dir.to_path_buf());
    for entry in fs::read_dir(&here).map_err(|e| at(&here, e))? {
        let entry = entry.map_err(|e| at(&here, e))?;
        let rel = dir.join(entry.file_name());
        let kind = entry.file_type().map_err(|e| at(&entry.path(), e))?;
        if RUNTIME_FILES.iter().any(|f| rel == Path::new(f)) {
            continue;
        }
        if kind.is_dir() {
            list(root, canonical_root, &rel, out)?;
        } else if kind.is_file() {
            out.files.push(rel);
        } else if kind.is_symlink() {
            // A link to a file in here becomes a copy of that file. Anything
            // else could lead out of the directory, or round in a circle.
            let inside = fs::canonicalize(entry.path())
                .is_ok_and(|t| t.starts_with(canonical_root) && t.is_file());
            if inside {
                out.files.push(rel);
            } else {
                out.left_out.push(rel);
            }
        }
        // Sockets, pipes and devices belong to a running process.
    }
    Ok(())
}

/// Copy `old` to `temp`, with paths into `old` changed to point into `new`.
fn copy_tree(
    old: &Path,
    canonical_old: &Path,
    new: &Path,
    temp: &Path,
    listing: &Listing,
    copy_file: CopyFile,
) -> Result<(), String> {
    let copied: HashSet<&Path> = listing
        .dirs
        .iter()
        .chain(&listing.files)
        .map(PathBuf::as_path)
        .collect();

    for dir in &listing.dirs {
        let to = temp.join(dir);
        create_private_dir(&to).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    let mut stamps = Vec::new();
    for file in &listing.files {
        let (from, to) = (old.join(file), temp.join(file));
        let at = |e: io::Error| format!("{}: {e}", from.display());
        if is_json(&from) {
            stamps.push((from.clone(), stamp(&from).map_err(at)?));
        }
        match rewritten_json(&from, canonical_old, new, &copied).map_err(at)? {
            Some(text) => {
                fs::write(&to, text).map_err(at)?;
                let mode = fs::metadata(&from).map_err(at)?.permissions();
                fs::set_permissions(&to, mode).map_err(at)?;
            }
            None => copy_file(&from, &to).map_err(at)?,
        }
    }
    // A Binate that is still running empties a file before it writes it, so the
    // copy may have half of one.
    for (from, before) in stamps {
        if stamp(&from).ok() != Some(before) {
            return Err(format!("{}: changed during the copy", from.display()));
        }
    }
    // Last and innermost first: a read-only directory takes no more files.
    #[cfg(unix)]
    for dir in listing.dirs.iter().rev() {
        let from = old.join(dir);
        fs::metadata(&from)
            .and_then(|m| fs::set_permissions(temp.join(dir), m.permissions()))
            .map_err(|e| format!("{}: {e}", from.display()))?;
    }
    Ok(())
}

fn is_json(file: &Path) -> bool {
    file.extension() == Some(OsStr::new("json"))
}

fn stamp(file: &Path) -> io::Result<(u64, SystemTime)> {
    let meta = fs::metadata(file)?;
    Ok((meta.len(), meta.modified()?))
}

/// Closed to others until it gets the permissions of the original.
fn create_private_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(path)
    }
    #[cfg(not(unix))]
    fs::create_dir(path)
}

/// The contents of a JSON file with its paths into the old directory changed,
/// or `None` when there are none (or it is no JSON file) and a plain copy does.
fn rewritten_json(
    file: &Path,
    canonical_old: &Path,
    new: &Path,
    copied: &HashSet<&Path>,
) -> io::Result<Option<String>> {
    if !is_json(file) {
        return Ok(None);
    }
    let Ok(mut value) = serde_json::from_slice(&fs::read(file)?) else {
        return Ok(None);
    };
    if !rewrite_paths(&mut value, canonical_old, new, copied) {
        return Ok(None);
    }
    Ok(Some(serde_json::to_string_pretty(&value)?))
}

fn rewrite_paths(
    value: &mut serde_json::Value,
    canonical_old: &Path,
    new: &Path,
    copied: &HashSet<&Path>,
) -> bool {
    use serde_json::Value;
    match value {
        Value::String(s) => match moved_path(Path::new(s), canonical_old, new, copied) {
            Some(path) => {
                *s = path;
                true
            }
            None => false,
        },
        // `|`, not `any`: every entry has to be visited.
        Value::Array(items) => items.iter_mut().fold(false, |changed, v| {
            changed | rewrite_paths(v, canonical_old, new, copied)
        }),
        Value::Object(map) => map.values_mut().fold(false, |changed, v| {
            changed | rewrite_paths(v, canonical_old, new, copied)
        }),
        _ => false,
    }
}

/// Where `path` is after the copy, if it is a path to something that was copied.
/// The old directory may be spelled another way (another case on macOS and
/// Windows, a link in the home path), so directories are compared, not text.
fn moved_path(
    path: &Path,
    canonical_old: &Path,
    new: &Path,
    copied: &HashSet<&Path>,
) -> Option<String> {
    if !path.is_absolute() {
        return None;
    }
    let old = path.ancestors().find(|a| {
        a.file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(OLD_DIR))
            && fs::canonicalize(a).is_ok_and(|a| a == canonical_old)
    })?;
    let inside = path.strip_prefix(old).ok()?;
    if !copied.contains(inside) {
        return None;
    }
    let moved = if inside.as_os_str().is_empty() {
        new.to_path_buf()
    } else {
        new.join(inside)
    };
    moved.to_str().map(String::from)
}

/// For `health` and `sessions_discover`: a Binate app or session that is still
/// running. Its sockets have the old name, so nothing here can list or stop it,
/// yet it holds its serial ports. `None` when there is none.
pub fn old_version_running() -> Option<serde_json::Value> {
    let sockets = old_sockets();
    if sockets.is_empty() {
        return None;
    }
    Some(serde_json::json!({
        "sockets": sockets,
        "note": "A Binate build from before the rename to Bothwire is still running. It keeps its \
                 serial ports open, and these tools can neither see nor stop its sessions. Ask \
                 the user to quit the Binate app and stop any `binate direct` session.",
    }))
}

fn is_old_socket_id(id: &str) -> bool {
    id == "app" || crate::ipc::looks_like_session_id(id)
}

#[cfg(not(windows))]
fn old_sockets() -> Vec<String> {
    let mut found: Vec<String> = fs::read_dir(crate::ipc::socket_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_str()
                .and_then(|n| n.strip_prefix(OLD_SOCKET_PREFIX)?.strip_suffix(".sock"))
                .is_some_and(is_old_socket_id)
        })
        .map(|e| e.path().display().to_string())
        // The file outlives a process that crashed.
        .filter(|path| crate::ipc::LocalStream::connect(path).is_ok())
        .collect();
    found.sort();
    found
}

/// Unlike a socket file, a pipe goes away with its process.
#[cfg(windows)]
fn old_sockets() -> Vec<String> {
    let mut found: Vec<String> = fs::read_dir(r"\\.\pipe\")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| {
            n.strip_prefix(OLD_SOCKET_PREFIX)
                .is_some_and(is_old_socket_id)
        })
        .map(|n| format!(r"\\.\pipe\{n}"))
        .collect();
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Barrier;

    /// A config parent with a Binate directory in it, as an old build left it.
    struct Home(tempfile::TempDir);

    impl Home {
        fn new() -> Self {
            Self(tempfile::tempdir().unwrap())
        }

        fn with_binate() -> Self {
            let home = Self::new();
            home.write("binate/settings.json", r#"{"font_size": 18}"#);
            home.write("binate/profiles.json", r#"[{"name": "Bench"}]"#);
            home.write("binate/decoders/meter.json", "{ \"id\" : 1 }\n");
            home.write("binate/notes/deep/readme.txt", "hello");
            home
        }

        fn at(&self, path: &str) -> PathBuf {
            self.0.path().join(path)
        }

        fn write(&self, path: &str, text: &str) {
            let path = self.at(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        fn read(&self, path: &str) -> String {
            fs::read_to_string(self.at(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
        }

        fn import(&self) -> Option<Report> {
            self.import_with(&|from, to| fs::copy(from, to).map(drop))
        }

        fn import_with(&self, copy: CopyFile) -> Option<Report> {
            import(&self.at("binate"), &self.at("bothwire"), &|| false, copy)
        }

        /// Every path below the config parent, with file contents.
        fn tree(&self, dir: &str) -> Vec<(PathBuf, Option<Vec<u8>>)> {
            fn walk(dir: &Path, out: &mut Vec<(PathBuf, Option<Vec<u8>>)>) {
                for entry in fs::read_dir(dir).unwrap().flatten() {
                    out.push((entry.path(), fs::read(entry.path()).ok()));
                    if entry.file_type().unwrap().is_dir() {
                        walk(&entry.path(), out);
                    }
                }
            }
            let mut out = Vec::new();
            walk(&self.at(dir), &mut out);
            out.sort();
            out
        }

        fn names(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(self.0.path())
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    fn disk_full(_: &Path, _: &Path) -> io::Result<()> {
        Err(io::Error::other("disk full"))
    }

    #[test]
    fn a_fresh_start_makes_nothing() {
        let home = Home::new();
        assert_eq!(home.import(), None);
        assert!(home.names().is_empty());
    }

    #[test]
    fn an_upgrade_copies_everything_but_runtime_state() {
        let home = Home::with_binate();
        home.write("binate/mcp-sessions.json", r#"[{"pid": 1}]"#);
        home.write("binate/mcp-sessions.lock", "");
        // Left by a process that was killed half way.
        home.write(".bothwire-import-dead/settings.json", "{");
        #[cfg(unix)]
        let _socket = std::os::unix::net::UnixListener::bind(home.at("binate/s.sock")).unwrap();
        let before = home.tree("binate");

        let report = home.import().expect("a report");
        assert!(!report.needs_attention, "{}", report.text);
        assert!(report.text.contains("unchanged"), "{}", report.text);

        for file in [
            "settings.json",
            "profiles.json",
            "decoders/meter.json",
            "notes/deep/readme.txt",
        ] {
            assert_eq!(
                home.read(&format!("bothwire/{file}")),
                home.read(&format!("binate/{file}"))
            );
        }
        assert!(!home.at("bothwire/mcp-sessions.json").exists());
        assert!(!home.at("bothwire/mcp-sessions.lock").exists());
        assert!(!home.at("bothwire/s.sock").exists());
        assert_eq!(home.names(), ["binate", "bothwire"]);
        assert_eq!(home.tree("binate"), before, "the old directory changed");
        assert_eq!(home.import(), None, "only once");
    }

    #[test]
    fn an_existing_bothwire_directory_wins() {
        let home = Home::with_binate();
        home.write("bothwire/settings.json", r#"{"font_size": 11}"#);
        let before = home.tree("bothwire");
        assert_eq!(home.import(), None);
        assert_eq!(home.tree("bothwire"), before);
        assert_eq!(home.names(), ["binate", "bothwire"]);
    }

    #[test]
    fn an_empty_bothwire_directory_does_not_block_the_import() {
        let home = Home::with_binate();
        fs::create_dir(home.at("bothwire")).unwrap();
        assert!(home.import().is_some());
        assert_eq!(home.read("bothwire/settings.json"), r#"{"font_size": 18}"#);
    }

    fn simultaneous_starts(prepare: impl Fn(&Home)) {
        for _ in 0..20 {
            let home = Home::with_binate();
            prepare(&home);
            for i in 0..30 {
                home.write(&format!("binate/decoders/{i}.json"), "{}");
            }
            let barrier = Barrier::new(6);
            let reports: Vec<_> = std::thread::scope(|s| {
                let starts: Vec<_> = (0..6)
                    .map(|_| {
                        s.spawn(|| {
                            barrier.wait();
                            let report = home.import();
                            // Whoever returns, winner or loser, reads it all.
                            assert_eq!(home.read("bothwire/settings.json"), r#"{"font_size": 18}"#);
                            assert_eq!(home.tree("bothwire/decoders").len(), 31);
                            report
                        })
                    })
                    .collect();
                starts
                    .into_iter()
                    .filter_map(|t| t.join().unwrap())
                    .collect()
            });
            assert_eq!(reports.len(), 1, "{reports:?}");
            assert!(!reports[0].needs_attention);
            assert_eq!(home.names(), ["binate", "bothwire"]);
        }
    }

    #[test]
    fn simultaneous_starts_end_with_one_complete_copy() {
        simultaneous_starts(|_| ());
    }

    // Unix only: Windows has no lock, so a start may find the moment between
    // the two renames, or make the copy a second time.
    #[cfg(unix)]
    #[test]
    fn simultaneous_retries_end_with_one_complete_copy() {
        simultaneous_starts(|home| {
            home.import_with(&disk_full).unwrap();
        });
    }

    /// Where there is no lock, two starts may copy at the same time.
    #[test]
    fn the_loser_of_a_race_uses_the_winners_copy() {
        let home = Home::with_binate();
        let lost = home.import_with(&|from, to| {
            home.write("bothwire/settings.json", "the winner's");
            fs::copy(from, to).map(drop)
        });
        assert_eq!(lost, None);
        assert_eq!(home.read("bothwire/settings.json"), "the winner's");
        assert_eq!(home.names(), ["binate", "bothwire"]);
    }

    #[test]
    fn only_what_a_failed_import_left_is_set_aside() {
        let home = Home::with_binate();
        home.write("bothwire/settings.json", "the winner's");
        assert!(set_aside_pending(&home.at("bothwire")).is_err());
        assert_eq!(home.read("bothwire/settings.json"), "the winner's");
        assert_eq!(home.names(), ["binate", "bothwire"]);
    }

    #[test]
    fn a_directory_with_only_runtime_state_is_nothing_to_import() {
        let home = Home::new();
        home.write("binate/mcp-sessions.json", "[]");
        home.write("binate/mcp-sessions.lock", "");
        assert_eq!(home.import(), None);
        assert_eq!(home.names(), ["binate"]);
    }

    #[test]
    fn a_file_that_changes_during_the_copy_fails_it() {
        let home = Home::with_binate();
        let failed = home
            .import_with(&|from, to| {
                fs::copy(from, to)?;
                if from.ends_with("settings.json") {
                    fs::write(from, r#"{"font_size": 18, "zoom": 2}"#)?;
                }
                Ok(())
            })
            .unwrap();
        assert!(failed.text.contains("settings.json: changed"), "{failed:?}");
        assert!(home.import().is_some());
        assert!(home.read("bothwire/settings.json").contains("zoom"));
    }

    #[test]
    fn a_failure_after_another_process_succeeded_does_not_mark_its_copy() {
        let home = Home::with_binate();
        home.import().unwrap();
        mark_pending(&home.at("bothwire"));
        assert!(is_settled(&home.at("bothwire")));
        assert_eq!(home.names(), ["binate", "bothwire"]);
    }

    #[test]
    fn a_failed_copy_is_tried_again_even_after_new_files_were_saved() {
        let home = Home::with_binate();
        let before = home.tree("binate");

        let failed = home.import_with(&disk_full).expect("a report");
        assert!(failed.needs_attention);
        assert!(failed.text.contains("disk full"), "{}", failed.text);
        assert!(!home.at("bothwire/settings.json").exists());
        assert_eq!(home.names(), ["binate", "bothwire"], "no leftovers");

        // The program carries on with defaults and saves them.
        home.write("bothwire/settings.json", r#"{"font_size": 12}"#);
        assert!(home.import_with(&disk_full).unwrap().needs_attention);
        assert_eq!(home.read("bothwire/settings.json"), r#"{"font_size": 12}"#);

        let report = home.import().expect("the next start tries again");
        // It replaced what they saved, so they have to hear about it.
        assert!(report.needs_attention);
        assert_eq!(home.read("bothwire/settings.json"), r#"{"font_size": 18}"#);
        let aside = home.names().pop().unwrap();
        assert!(aside.starts_with("bothwire-before-import-"), "{aside}");
        assert!(report.text.contains(&aside), "{}", report.text);
        assert_eq!(
            home.read(&format!("{aside}/settings.json")),
            r#"{"font_size": 12}"#
        );
        assert_eq!(home.import(), None);
        assert_eq!(home.tree("binate"), before);
    }

    #[test]
    fn a_retry_waits_for_an_app_that_runs_on_defaults() {
        let home = Home::with_binate();
        let import_beside_app = || {
            import(
                &home.at("binate"),
                &home.at("bothwire"),
                &|| true,
                &|from, to| fs::copy(from, to).map(drop),
            )
        };
        home.import_with(&disk_full).unwrap();
        assert_eq!(import_beside_app(), None);
        assert!(!home.at("bothwire/settings.json").exists());
        assert!(home.import().is_some());
        // Only a retry waits: without a failure the app has nothing to overwrite.
        fs::remove_dir_all(home.at("bothwire")).unwrap();
        assert!(import_beside_app().is_some());
    }

    #[test]
    fn a_failed_copy_leaves_nothing_to_set_aside_if_nothing_was_saved() {
        let home = Home::with_binate();
        home.import_with(&disk_full).unwrap();
        assert!(home.import().is_some());
        assert_eq!(home.names(), ["binate", "bothwire"]);
        assert!(!home.at("bothwire").join(PENDING).exists());
    }

    #[test]
    fn paths_into_the_old_directory_follow_what_was_copied() {
        let home = Home::with_binate();
        home.write("binate/scripts/run.py", "");
        home.write("binate/mcp-sessions.json", "[]");
        let old = |p: &str| json!(home.at("binate").join(p));
        let new = |p: &str| json!(home.at("bothwire").join(p));
        let settings = json!({
            "batch_folder_path": old("scripts"),
            "root": home.at("binate"),
            "recent": [{"identity_file": old("scripts/run.py")}],
            "gone": old("deleted.log"),
            "runtime": old("mcp-sessions.json"),
            "sibling": home.at("binate-logs/a.log"),
            "elsewhere": home.at("other/binate"),
            "text": format!("cat {}", home.at("binate/scripts/run.py").display()),
            "relative": "binate/scripts",
            "number": 115200,
        });
        home.write("binate/settings.json", &settings.to_string());

        home.import().unwrap();

        let mut expected = settings.clone();
        expected["batch_folder_path"] = new("scripts");
        expected["root"] = json!(home.at("bothwire"));
        expected["recent"][0]["identity_file"] = new("scripts/run.py");
        let copied: serde_json::Value =
            serde_json::from_str(&home.read("bothwire/settings.json")).unwrap();
        assert_eq!(copied, expected);
        assert_eq!(home.read("binate/settings.json"), settings.to_string());
        // A file without such paths is copied byte for byte.
        assert_eq!(
            home.read("bothwire/decoders/meter.json"),
            "{ \"id\" : 1 }\n"
        );
    }

    /// macOS and Windows ignore case, and the Swift app spelled it `Binate`.
    #[test]
    fn a_path_spelled_in_another_case_is_the_same_directory_if_the_disk_says_so() {
        let home = Home::with_binate();
        let path = home.at("Binate/decoders");
        let same = path.exists();
        home.write(
            "binate/settings.json",
            &json!({"batch_folder_path": path}).to_string(),
        );
        home.import().unwrap();
        let copied: serde_json::Value =
            serde_json::from_str(&home.read("bothwire/settings.json")).unwrap();
        let expected = if same {
            home.at("bothwire").join("decoders")
        } else {
            path
        };
        assert_eq!(copied["batch_folder_path"], json!(expected));
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed_out_of_the_directory() {
        use std::os::unix::fs::symlink;
        let home = Home::with_binate();
        home.write("dotfiles/macros.json", "outside");
        symlink(
            home.at("dotfiles/macros.json"),
            home.at("binate/macros.json"),
        )
        .unwrap();
        symlink(home.at("dotfiles"), home.at("binate/dotfiles")).unwrap();
        symlink(home.at("binate"), home.at("binate/decoders/loop")).unwrap();
        symlink("nowhere", home.at("binate/dangling")).unwrap();
        symlink("settings.json", home.at("binate/same.json")).unwrap();

        let report = home.import().unwrap();

        for left_out in ["macros.json", "dotfiles", "decoders/loop", "dangling"] {
            let copy = home.at("bothwire").join(left_out);
            assert!(copy.symlink_metadata().is_err(), "{left_out}");
            assert!(report.text.contains(left_out), "{}", report.text);
        }
        assert!(report.needs_attention);
        // A link to a file inside becomes that file, not a way back.
        let same = home.at("bothwire/same.json");
        assert!(same.symlink_metadata().unwrap().is_file());
        assert_eq!(home.read("bothwire/same.json"), r#"{"font_size": 18}"#);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_an_empty_directory_stays_and_is_filled() {
        use std::os::unix::fs::symlink;
        let home = Home::with_binate();
        fs::create_dir_all(home.at("dotfiles/bw")).unwrap();
        symlink(home.at("dotfiles/bw"), home.at("bothwire")).unwrap();
        assert!(!home.import().unwrap().needs_attention);
        assert!(home.at("bothwire").is_symlink());
        assert_eq!(
            home.read("dotfiles/bw/settings.json"),
            r#"{"font_size": 18}"#
        );
        assert_eq!(home.import(), None);
        assert_eq!(home.names(), ["binate", "bothwire", "dotfiles"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_into_the_old_directory_never_changes_it() {
        use std::os::unix::fs::symlink;
        let home = Home::with_binate();
        fs::create_dir(home.at("binate/empty")).unwrap();
        let before = home.tree("binate");
        for to in ["binate/empty", "binate", "nowhere"] {
            symlink(home.at(to), home.at("bothwire")).unwrap();
            assert_eq!(home.import(), None, "{to}");
            assert_eq!(home.tree("binate"), before, "{to}");
            fs::remove_file(home.at("bothwire")).unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn permissions_are_kept() {
        use std::os::unix::fs::PermissionsExt;
        let home = Home::with_binate();
        let mode = |p: &str| fs::metadata(home.at(p)).unwrap().permissions().mode() & 0o777;
        let chmod =
            |p: &str, m| fs::set_permissions(home.at(p), fs::Permissions::from_mode(m)).unwrap();
        chmod("binate", 0o750);
        chmod("binate/profiles.json", 0o600);
        chmod("binate/decoders", 0o555);
        home.import().unwrap();
        assert_eq!(mode("bothwire"), 0o750);
        assert_eq!(mode("bothwire/profiles.json"), 0o600);
        assert_eq!(mode("bothwire/decoders"), 0o555);
        // Or the temporary directory cannot be removed.
        chmod("binate/decoders", 0o755);
        chmod("bothwire/decoders", 0o755);
    }
}

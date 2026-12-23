//! Reading and writing the JSON files in the config directory without losing
//! what is in them (gh #384).
//!
//! A write replaces the file in one step, so an interrupted one leaves the old
//! file. A file that can't be read, or only in part, is copied before anything
//! writes over it, and what can be read of it is used.

use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;
use std::fmt::Display;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What was wrong with a config file, for the person whose settings it holds.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    pub file: String,
    /// Why nothing in the file could be used. `None` when only `lost` was.
    pub unreadable: Option<String>,
    /// The parts that have their default now or, in a list, are left out.
    pub lost: Vec<String>,
    /// Where the file as it was is kept.
    pub copy: Option<String>,
    /// Why there is no copy. Nothing is written to the file then.
    pub copy_error: Option<String>,
}

impl Problem {
    /// Print it on stderr: stdout is the CLI's output and the MCP server's
    /// protocol.
    pub fn say(&self) {
        // Not `eprintln!`, which panics when nothing reads stderr.
        let _ = writeln!(io::stderr(), "{self}");
    }
}

impl Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.unreadable {
            Some(why) => write!(
                f,
                "{} could not be read ({why}), so nothing in it is in use.",
                self.file
            )?,
            None => write!(
                f,
                "Parts of {} could not be read, and are reset or left out: {}. Everything else \
                 was kept.",
                self.file,
                self.lost.join(", ")
            )?,
        }
        if let Some(copy) = &self.copy {
            write!(f, " The file as it was is kept in {copy}.")?;
        }
        if let Some(e) = &self.copy_error {
            write!(
                f,
                " It could not be copied ({e}), so Bothwire will not write to it. Fix that and \
                 start Bothwire again."
            )?;
        }
        Ok(())
    }
}

/// One JSON file in the config directory.
pub struct ConfigFile {
    path: PathBuf,
    /// What could be used of the file.
    contents: Value,
    problem: Option<Problem>,
}

impl ConfigFile {
    /// `path`, without looking at what is there.
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            contents: Value::Null,
            problem: None,
        }
    }

    /// Read `path`, leaving out the parts that are not what `T` expects there.
    /// The default when there is no such file.
    pub fn read<T>(path: PathBuf) -> (T, Self)
    where
        T: Default + Serialize + DeserializeOwned,
    {
        let mut file = Self::new(path);
        let bytes = match retry(&[SHARING_VIOLATION], || fs::read(&file.path)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return (T::default(), file),
            Err(e) => {
                // The file may be perfectly good, so nothing is written to it,
                // not even once it can be read: that takes a new start.
                file.found(Some(e.to_string()), Vec::new(), Err(e));
                return (T::default(), file);
            }
        };
        let mut lost = Vec::new();
        // Some Windows editors begin a file with a byte order mark.
        let json = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
        let read = serde_json::from_slice(json)
            .map_err(|e| e.to_string())
            .and_then(|value| {
                // An empty list would pass for a struct of defaults.
                let expected = serde_json::to_value(T::default()).map_err(|e| e.to_string())?;
                if std::mem::discriminant(&value) != std::mem::discriminant(&expected) {
                    return Err("not what belongs in this file".to_string());
                }
                let fits = |v: &Value| T::deserialize(v).is_ok();
                let value = usable(value, "", &fits, &mut lost).unwrap_or(expected);
                let read = T::deserialize(&value).map_err(|e| e.to_string())?;
                Ok((read, value))
            });
        match read {
            Ok((read, contents)) => {
                if !lost.is_empty() {
                    let copy = keep_copy(&file.path, &bytes);
                    file.found(None, lost, copy);
                }
                file.contents = contents;
                (read, file)
            }
            Err(why) => {
                let copy = keep_copy(&file.path, &bytes);
                file.found(Some(why), Vec::new(), copy);
                (T::default(), file)
            }
        }
    }

    fn found(&mut self, unreadable: Option<String>, lost: Vec<String>, copy: io::Result<PathBuf>) {
        let (copy, copy_error) = match copy {
            Ok(copy) => (Some(copy.display().to_string()), None),
            Err(e) => (None, Some(e.to_string())),
        };
        self.problem = Some(Problem {
            file: self.path.display().to_string(),
            unreadable,
            lost,
            copy,
            copy_error,
        });
    }

    /// What was wrong when the file was read.
    pub fn problem(&self) -> Option<&Problem> {
        self.problem.as_ref()
    }

    /// What could be used of the file when it was read.
    pub fn contents(&self) -> &Value {
        &self.contents
    }

    /// Replace the file's contents. On an error the file is as it was.
    pub fn write<T: Serialize>(&self, value: &T) -> Result<(), String> {
        let failed = |e: String| format!("{}: {e}", self.path.display());
        if let Some(e) = self.problem.as_ref().and_then(|p| p.copy_error.as_ref()) {
            return Err(failed(format!(
                "not written to, because the file could not be copied when Bothwire started \
                 ({e}). Fix that and start Bothwire again"
            )));
        }
        let json = serde_json::to_string_pretty(value).map_err(|e| failed(e.to_string()))?;
        fs::create_dir_all(dir_of(&self.path))
            .and_then(|()| replace(&self.path, json.as_bytes()))
            .map_err(|e| failed(e.to_string()))
    }
}

/// `value` without the parts that keep it from fitting, whose names go to
/// `lost`. `None` when nothing is left that fits.
///
/// A part is tried on its own, in otherwise empty surroundings. So a list
/// loses its bad entries and a struct whose fields all have defaults loses its
/// bad fields, but an entry that needs its other fields goes as a whole. Half a
/// macro or half a connection is worse than none.
fn usable(
    value: Value,
    name: &str,
    fits: &dyn Fn(&Value) -> bool,
    lost: &mut Vec<String>,
) -> Option<Value> {
    if fits(&value) {
        return Some(value);
    }
    let inside = |part: &str| match name {
        "" => part.to_string(),
        _ => format!("{name}.{part}"),
    };
    let mut lost_inside = Vec::new();
    let rest = match value {
        Value::Object(map) => map
            .into_iter()
            .filter_map(|(key, v)| {
                let fits = |v: &Value| fits(&Value::from_iter([(key.clone(), v.clone())]));
                let v = usable(v, &inside(&key), &fits, &mut lost_inside)?;
                Some((key, v))
            })
            .collect(),
        Value::Array(items) => items
            .into_iter()
            .enumerate()
            .filter_map(|(i, v)| {
                let title = ["name", "label"].iter().find_map(|k| v.get(k)?.as_str());
                let entry = title.map_or_else(|| format!("#{}", i + 1), str::to_string);
                let fits = |v: &Value| fits(&Value::from(vec![v.clone()]));
                usable(v, &inside(&entry), &fits, &mut lost_inside)
            })
            .collect(),
        _ => Value::Null,
    };
    if rest.is_null() || !fits(&rest) {
        lost.push(name.to_string());
        return None;
    }
    lost.append(&mut lost_inside);
    Some(rest)
}

/// Keep `bytes`, the contents of a damaged `path`, beside it. A copy with the
/// same contents will do, so that starting again and again makes only one.
fn keep_copy(path: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    let prefix = format!("{}.damaged-", file_name(path));
    let same = fs::read_dir(dir_of(path))?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
        .map(|e| e.path())
        .find(|copy| fs::read(copy).is_ok_and(|b| b == bytes));
    if let Some(same) = same {
        return Ok(same);
    }
    let like = fs::metadata(path).ok();
    let now = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let mut copy = path.with_file_name(format!("{prefix}{now}"));
    let mut n = 1;
    loop {
        match write_new(&copy, bytes, like.as_ref()) {
            Ok(()) => return Ok(copy),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                n += 1;
                copy = path.with_file_name(format!("{prefix}{now}-{n}"));
            }
            Err(e) => {
                let _ = fs::remove_file(&copy);
                return Err(e);
            }
        }
    }
}

/// Make `bytes` the contents of `path` in one step: whatever happens, the file
/// has either the old contents or all of the new ones.
fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let target = follow_links(path);
    // Opened for writing, though only the rename changes it: that would also
    // replace a file the user has write-protected.
    let open = || OpenOptions::new().write(true).open(&target);
    let old = match retry(&[SHARING_VIOLATION], open) {
        Ok(file) => Some(file.metadata()?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let temp = target.with_file_name(format!(
        ".{}.{}.tmp",
        file_name(&target),
        uuid::Uuid::new_v4()
    ));
    let done = write_new(&temp, bytes, old.as_ref()).and_then(|()| rename(&temp, &target));
    if done.is_err() {
        let _ = fs::remove_file(&temp);
    }
    done
}

/// Where `path` leads, so that a link into someone's dotfiles stays a link.
/// Unlike `canonicalize`, also when nothing is there yet.
fn follow_links(path: &Path) -> PathBuf {
    let mut path = path.to_path_buf();
    // Links that go round in a circle fail when the file is opened.
    for _ in 0..40 {
        let Ok(to) = fs::read_link(&path) else { break };
        path = dir_of(&path).join(to);
    }
    path
}

/// Create `path` with `bytes` in it, on the disk and not only in its cache,
/// with the owner and permissions of `like`.
fn write_new(path: &Path, bytes: &[u8], like: Option<&fs::Metadata>) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if like.is_some() {
        use std::os::unix::fs::OpenOptionsExt;
        // Closed to others until it has the permissions of the original.
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    if let Some(like) = like {
        // `sudo bothwire` must not leave the user a file only root can write.
        // Anyone else may not give files away, and need not.
        #[cfg(unix)]
        {
            use std::os::unix::fs::{fchown, MetadataExt};
            let _ = fchown(&file, Some(like.uid()), Some(like.gid()));
        }
        // A file system without permissions is no reason not to save.
        let _ = file.set_permissions(like.permissions());
    }
    flush(&file)
}

/// `sync_all`, where the file system can do that. Some network drives can't.
fn flush(file: &File) -> io::Result<()> {
    match file.sync_all() {
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput
            ) =>
        {
            Ok(())
        }
        #[cfg(unix)]
        Err(e) if e.raw_os_error() == Some(libc::ENOTTY) => Ok(()),
        done => done,
    }
}

// Windows error codes.
const ACCESS_DENIED: i32 = 5;
const SHARING_VIOLATION: i32 = 32;

/// `fs::rename`, trying for a second on Windows. It does not replace a file
/// that is open, nor move a directory with an open file in it.
pub(crate) fn rename(from: &Path, to: &Path) -> io::Result<()> {
    retry(&[ACCESS_DENIED, SHARING_VIOLATION], || fs::rename(from, to))
}

/// `op`, on Windows again for a second while it fails with one of `codes`:
/// virus scanners and backups open files for a moment.
fn retry<T>(codes: &[i32], op: impl Fn() -> io::Result<T>) -> io::Result<T> {
    let tries = if cfg!(windows) { 20 } else { 0 };
    for _ in 0..tries {
        match op() {
            Err(e) if e.raw_os_error().is_some_and(|code| codes.contains(&code)) => {
                std::thread::sleep(Duration::from_millis(50));
            }
            done => return done,
        }
    }
    op()
}

fn dir_of(path: &Path) -> &Path {
    match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    /// The names in `dir`, sorted.
    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn read_list(path: &Path) -> (Vec<u8>, ConfigFile) {
        ConfigFile::read(path.to_path_buf())
    }

    #[test]
    fn a_missing_file_is_no_problem_and_a_write_makes_it() {
        let dir = dir();
        let path = dir.path().join("new").join("list.json");
        let (list, file) = read_list(&path);
        assert_eq!((list, file.problem()), (vec![], None));
        assert!(!path.parent().unwrap().exists());

        file.write(&vec![1u8, 2]).unwrap();
        assert_eq!(read_list(&path).0, [1, 2]);
        assert_eq!(names(path.parent().unwrap()), ["list.json"], "no leftovers");
    }

    #[test]
    fn a_list_loses_only_its_bad_entries() {
        let dir = dir();
        let path = dir.path().join("list.json");
        fs::write(&path, r#"[1, "x", 3, {"name": "Garage"}, 999]"#).unwrap();
        let (list, file) = read_list(&path);
        assert_eq!(list, [1, 3]);
        assert_eq!(file.problem().unwrap().lost, ["#2", "Garage", "#5"]);
    }

    #[test]
    fn each_different_damage_is_copied_once() {
        let dir = dir();
        let path = dir.path().join("list.json");
        // Fast enough for several copies in one second.
        let copies: Vec<_> = (0..8)
            .map(|i| {
                let damage = format!("damage {i}");
                fs::write(&path, &damage).unwrap();
                let copy = || read_list(&path).1.problem().unwrap().copy.clone().unwrap();
                let first = copy();
                assert_eq!(copy(), first);
                (first, damage)
            })
            .collect();
        // The first one above all: it is what the user had before any repairs.
        for (copy, damage) in &copies {
            assert_eq!(&fs::read_to_string(copy).unwrap(), damage);
        }
        assert_eq!(names(dir.path()).len(), copies.len() + 1);
    }

    #[test]
    fn a_byte_order_mark_is_no_damage() {
        let dir = dir();
        let path = dir.path().join("list.json");
        fs::write(&path, "\u{feff}[1, 2]").unwrap();
        let (list, file) = read_list(&path);
        assert_eq!((list, file.problem()), (vec![1, 2], None));
    }

    #[test]
    fn a_problem_says_what_was_lost_and_where_the_copy_is() {
        let mut problem = Problem {
            file: "/c/settings.json".into(),
            unreadable: None,
            lost: vec!["font_size".into(), "layout".into()],
            copy: Some("/c/copy".into()),
            copy_error: None,
        };
        let text = problem.to_string();
        for part in ["/c/settings.json", "font_size, layout", "kept in /c/copy"] {
            assert!(text.contains(part), "{text}");
        }
        problem.unreadable = Some("EOF at line 1".into());
        problem.copy = None;
        problem.copy_error = Some("disk full".into());
        let text = problem.to_string();
        for part in [
            "EOF at line 1",
            "nothing in it",
            "disk full",
            "will not write",
        ] {
            assert!(text.contains(part), "{text}");
        }
    }

    #[test]
    fn a_failed_write_leaves_nothing_behind() {
        let dir = dir();
        let path = dir.path().join("list.json");
        let (_, file) = read_list(&path);
        fs::create_dir(&path).unwrap();
        file.write(&[1]).unwrap_err();
        assert_eq!(names(dir.path()), ["list.json"]);
    }

    /// Another program that lets nobody else write has the file open for a
    /// moment.
    #[cfg(windows)]
    #[test]
    fn a_file_that_is_open_for_a_moment_is_read_and_written() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = dir();
        let path = dir.path().join("list.json");
        fs::write(&path, "[1]").unwrap();
        let hold = || {
            let held = OpenOptions::new().read(true).share_mode(0).open(&path);
            let held = held.unwrap();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(200));
                drop(held);
            })
        };
        let holder = hold();
        let (list, file) = read_list(&path);
        assert_eq!((list, file.problem()), (vec![1], None));
        holder.join().unwrap();

        let holder = hold();
        file.write(&[2]).unwrap();
        holder.join().unwrap();
        assert_eq!(read_list(&path).0, [2]);
    }

    #[cfg(unix)]
    mod unix {
        use super::*;
        use serde_json::json;
        use std::os::unix::fs::{symlink, PermissionsExt};

        fn mode(path: &Path) -> u32 {
            fs::metadata(path).unwrap().permissions().mode() & 0o777
        }

        fn chmod(path: &Path, mode: u32) {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        }

        #[test]
        fn a_write_and_a_copy_keep_the_permissions() {
            let dir = dir();
            let path = dir.path().join("list.json");
            for m in [0o600, 0o640, 0o664] {
                fs::write(&path, format!("damaged {m}")).unwrap();
                chmod(&path, m);
                let (_, file) = read_list(&path);
                file.write(&json!([1])).unwrap();
                assert_eq!(mode(&path), m);
                let copy = file.problem().unwrap().copy.as_ref().unwrap();
                assert_eq!(mode(Path::new(copy)), m);
            }
        }

        #[test]
        fn a_write_protected_file_is_not_replaced() {
            let dir = dir();
            let path = dir.path().join("list.json");
            fs::write(&path, "[1]").unwrap();
            chmod(&path, 0o444);
            if OpenOptions::new().write(true).open(&path).is_ok() {
                return; // root writes everything
            }
            read_list(&path).1.write(&json!([2])).unwrap_err();
            assert_eq!(fs::read_to_string(&path).unwrap(), "[1]");
        }

        #[test]
        fn a_link_stays_and_its_target_is_written() {
            let dir = dir();
            let (config, dotfiles) = (dir.path().join("config"), dir.path().join("dotfiles"));
            fs::create_dir(&config).unwrap();
            fs::create_dir(&dotfiles).unwrap();
            let link = config.join("list.json");
            // Through a second link, and to nothing at first.
            symlink("second", &link).unwrap();
            symlink("../dotfiles/real.json", config.join("second")).unwrap();

            for damaged in [None, Some("damaged")] {
                if let Some(text) = damaged {
                    fs::write(dotfiles.join("real.json"), text).unwrap();
                }
                read_list(&link).1.write(&json!([1])).unwrap();
                assert!(link.is_symlink() && config.join("second").is_symlink());
                assert_eq!(read_list(&dotfiles.join("real.json")).0, [1]);
            }
            // The copy is the app's, not something for the dotfiles.
            assert_eq!(names(&dotfiles), ["real.json"]);
            assert_eq!(names(&config).len(), 3);
        }

        #[test]
        fn a_file_that_could_not_be_read_is_not_written_to() {
            let dir = dir();
            let path = dir.path().join("list.json");
            fs::write(&path, "[1]").unwrap();
            chmod(&path, 0o200);
            if fs::read(&path).is_ok() {
                return; // root reads everything
            }
            let (_, file) = read_list(&path);
            let problem = file.problem().unwrap();
            assert!(problem.copy.is_none() && problem.copy_error.is_some());
            file.write(&json!([2])).unwrap_err();

            // Not once it can be read either: it was good all along.
            chmod(&path, 0o600);
            file.write(&json!([2])).unwrap_err();
            let (list, file) = read_list(&path);
            assert_eq!((list, file.problem()), (vec![1], None));
            file.write(&json!([2])).unwrap();
        }

        #[test]
        fn a_damaged_file_that_could_not_be_copied_is_not_written_to() {
            let dir = dir();
            let path = dir.path().join("list.json");
            fs::write(&path, "damaged").unwrap();
            chmod(dir.path(), 0o500);
            let (_, file) = read_list(&path);
            chmod(dir.path(), 0o700);
            if file.problem().unwrap().copy.is_some() {
                return; // root writes everywhere
            }
            let error = file.write(&json!([1])).unwrap_err();
            assert!(error.contains("start Bothwire again"), "{error}");
            assert_eq!(fs::read_to_string(&path).unwrap(), "damaged");

            // The next start makes the copy.
            let (_, file) = read_list(&path);
            file.write(&json!([1])).unwrap();
            let copy = file.problem().unwrap().copy.as_ref().unwrap();
            assert_eq!(fs::read_to_string(copy).unwrap(), "damaged");
            assert_eq!(read_list(&path).0, [1]);
        }
    }
}

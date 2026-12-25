//! The folder a shell or SSH session is in, for its tab and the sessions pane
//! (gh #445).
//!
//! There are two sources. The shell process itself is asked after it printed
//! something ([`after_output`], `PtySession::look_at_shell`), which needs no
//! setup in the shell but works only on this computer, on macOS and Linux. And
//! some shells send their folder with each prompt (OSC 7), which the terminal in
//! the window reads and passes on. That one works through SSH too.
//!
//! The folder is only shown. It is never written to a file.

use std::sync::mpsc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Output has settled when nothing came for this long.
const SETTLE: Duration = Duration::from_millis(100);
/// Do not wait longer than this for output to settle: a background job can print
/// all the time.
const MAX_WAIT: Duration = Duration::from_millis(700);

/// A folder, ready to be shown.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Folder {
    /// In full.
    pub path: String,
    /// With `~` for the user's home folder, if it is on this computer.
    pub label: String,
    /// The other computer it is on, if a program such as `ssh` named one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
}

impl Folder {
    fn here(path: &str) -> Self {
        Self {
            path: printable(path),
            label: printable(&with_tilde(path, homes())),
            host: None,
        }
    }

    fn on(host: &str, path: &str) -> Self {
        let path = printable(path);
        Self {
            label: path.clone(),
            path,
            host: Some(printable(host)).filter(|h| !h.is_empty()),
        }
    }
}

/// What the shell process of a local session is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellLook {
    pub folder: String,
    /// The process group that has the terminal, if it is not the shell: a
    /// program that it started.
    pub program: Option<i32>,
}

/// The folder that is shown for a session, if any.
#[derive(Debug, Default)]
pub struct ShownFolder {
    folder: Option<Folder>,
    /// The program that told it, such as `ssh`, if the shell started one. Holds
    /// until that program ends or the shell has the terminal back.
    from_program: Option<i32>,
}

impl ShownFolder {
    pub fn get(&self) -> Option<&Folder> {
        self.folder.as_ref()
    }

    /// The shell process was looked at. Returns whether the folder changed.
    pub fn looked(&mut self, look: ShellLook) -> bool {
        if look.program.is_some() && self.from_program.is_some_and(is_running) {
            return false;
        }
        self.from_program = None;
        self.show(Folder::here(&look.folder))
    }

    /// OSC 7 arrived in a local shell. Returns whether the folder changed.
    ///
    /// `look` is the shell process now. It knows better than its own prompt, so
    /// only a program in front of it is believed: an `ssh`, a container or another
    /// shell. Where the process cannot be asked (Windows), the shell's own word
    /// counts, and that of another computer only if the shell sends its folder
    /// too. Otherwise nothing would take the other one's away again.
    pub fn told_in_shell(&mut self, look: Option<ShellLook>, host: &str, path: &str) -> bool {
        let here = is_this_computer(host, &host_name());
        let believed = match &look {
            Some(look) => look.program.is_some(),
            None => here || self.folder.is_some(),
        };
        if !believed {
            return false;
        }
        self.from_program = look.and_then(|look| look.program);
        self.show(if here {
            Folder::here(path)
        } else {
            Folder::on(host, path)
        })
    }

    /// OSC 7 arrived in an SSH session. Returns whether the folder changed.
    pub fn told_over_ssh(&mut self, host: &str, path: &str) -> bool {
        self.show(Folder::on(host, path))
    }

    fn show(&mut self, folder: Folder) -> bool {
        let changed = self.folder.as_ref() != Some(&folder);
        self.folder = Some(folder);
        changed
    }
}

/// Call `f` on a thread of its own after there was output. The returned function
/// says that there was some; it never waits, so a reader thread can call it.
///
/// `f` runs once output has settled, or every [`MAX_WAIT`] while it does not.
/// Without output the thread sleeps. It ends when the returned function is dropped.
pub fn after_output(mut f: impl FnMut() + Send + 'static) -> impl Fn() + Send + 'static {
    let (tx, rx) = mpsc::sync_channel::<()>(1);
    std::thread::spawn(move || {
        while rx.recv().is_ok() {
            let start = Instant::now();
            loop {
                std::thread::sleep(SETTLE);
                if rx.try_recv().is_err() || start.elapsed() >= MAX_WAIT {
                    break;
                }
            }
            f();
        }
    });
    move || {
        // Full means that the thread has yet to see the last one.
        let _ = tx.try_send(());
    }
}

/// Whether a process group still has a process.
#[cfg(unix)]
fn is_running(group: i32) -> bool {
    if group <= 1 {
        return false; // To kill(), these are not one group.
    }
    // SAFETY: signal 0 is not sent, only checked.
    let found = unsafe { libc::kill(-group, 0) } == 0;
    // It can belong to another user, after `sudo`.
    found || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(not(unix))]
fn is_running(_group: i32) -> bool {
    false
}

/// The working folder of a process. `None` if it cannot be read, and always on
/// systems other than macOS and Linux.
#[cfg(target_os = "macos")]
pub fn folder_of_process(pid: u32) -> Option<String> {
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>();
    // SAFETY: the struct holds only numbers, for which zero is valid.
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is `size` bytes long and outlives the call.
    let got = unsafe {
        libc::proc_pidinfo(
            pid as libc::c_int,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            (&raw mut info).cast(),
            size as libc::c_int,
        )
    };
    if got != size as libc::c_int {
        return None;
    }
    let path = info.pvi_cdir.vip_path.as_flattened();
    let path: Vec<u8> = path
        .iter()
        .map(|&c| c as u8)
        .take_while(|&b| b != 0)
        .collect();
    (!path.is_empty()).then(|| String::from_utf8_lossy(&path).into_owned())
}

#[cfg(target_os = "linux")]
pub fn folder_of_process(pid: u32) -> Option<String> {
    let link = std::fs::read_link(format!("/proc/{pid}/cwd")).ok()?;
    Some(without_deleted_mark(&link.to_string_lossy()).to_string())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn folder_of_process(_pid: u32) -> Option<String> {
    None
}

/// Linux adds this to the path of a folder that was deleted.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn without_deleted_mark(path: &str) -> &str {
    path.strip_suffix(" (deleted)").unwrap_or(path)
}

/// Whether `host`, from OSC 7, is this computer, whose name is `own`. Only the
/// first part counts, because macOS changes the rest with the network.
fn is_this_computer(host: &str, own: &str) -> bool {
    let first = |name: &str| {
        let name = name.split('.').next().unwrap_or_default();
        name.to_ascii_lowercase()
    };
    host.is_empty() || first(host) == "localhost" || first(host) == first(own)
}

#[cfg(unix)]
fn host_name() -> String {
    let mut name = [0u8; 256];
    // SAFETY: the length is that of the buffer.
    let failed = unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len()) } != 0;
    if failed {
        return String::new();
    }
    let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
    String::from_utf8_lossy(&name[..end]).into_owned()
}

#[cfg(not(unix))]
fn host_name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_default()
}

/// The user's home folder, as it is set and as a process reports it, which
/// differs if there is a link in the path.
fn homes() -> &'static [String] {
    static HOMES: OnceLock<Vec<String>> = OnceLock::new();
    HOMES.get_or_init(|| {
        let home = dirs::home_dir();
        let real = home.as_ref().and_then(|h| h.canonicalize().ok());
        let both = [home, real].into_iter().flatten();
        both.map(|h| h.to_string_lossy().into_owned()).collect()
    })
}

/// `path` with `~` in place of the home folder.
fn with_tilde(path: &str, homes: &[String]) -> String {
    for home in homes {
        let home = home.trim_end_matches(['/', '\\']);
        let Some((start, rest)) = path.split_at_checked(home.len()) else {
            continue;
        };
        let same = start == home || (cfg!(windows) && start.eq_ignore_ascii_case(home));
        if same && !home.is_empty() && (rest.is_empty() || rest.starts_with(['/', '\\'])) {
            return format!("~{rest}");
        }
    }
    path.to_string()
}

/// Folder and host names can hold anything. Show what would break the line or
/// change the order of the text around it as U+FFFD.
fn printable(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\u{061c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' => char::REPLACEMENT_CHARACTER,
            c if c.is_control() => char::REPLACEMENT_CHARACTER,
            c => c,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    /// With another program than the shell in front: the one that runs this test.
    fn look(folder: &str, shell_in_front: bool) -> Option<ShellLook> {
        #[cfg(unix)]
        // SAFETY: it only returns a number.
        let own = unsafe { libc::getpgrp() };
        #[cfg(not(unix))]
        let own = 2;
        Some(ShellLook {
            folder: folder.into(),
            program: (!shell_in_front).then_some(own),
        })
    }

    fn shown(folder: &ShownFolder) -> (Option<&str>, &str) {
        let f = folder.get().expect("no folder");
        (f.host.as_deref(), &f.path)
    }

    #[test]
    fn a_look_counts_only_when_the_folder_changed() {
        let mut f = ShownFolder::default();
        assert!(f.looked(look("/a", true).unwrap()));
        assert!(!f.looked(look("/a", true).unwrap()));
        assert!(!f.looked(look("/a", false).unwrap()));
        assert!(f.looked(look("/b", true).unwrap()));
        assert_eq!(shown(&f), (None, "/b"));
    }

    #[cfg(unix)]
    #[test]
    fn an_ssh_in_a_shell_shows_its_folder_until_it_ends() {
        let mut f = ShownFolder::default();
        f.looked(look("/a", true).unwrap());
        assert!(f.told_in_shell(look("/a", false), "far", "/srv"));
        assert_eq!(shown(&f), (Some("far"), "/srv"));
        // It prints, and the shell behind it is still where it was.
        assert!(!f.looked(look("/a", false).unwrap()));
        assert!(f.told_in_shell(look("/a", false), "far", "/srv/www"));
        // Back at the shell's own prompt, which sends nothing.
        assert!(f.looked(look("/a", true).unwrap()));
        assert_eq!(shown(&f), (None, "/a"));
    }

    #[test]
    fn another_shell_in_the_shell_shows_its_folder() {
        let mut f = ShownFolder::default();
        f.looked(look("/a", true).unwrap());
        assert!(f.told_in_shell(look("/a", false), "", "/b"));
        assert_eq!(shown(&f), (None, "/b"));
    }

    /// Such as from `cat` of a file with OSC 7 in it, or with the name the
    /// computer had on another network.
    #[test]
    fn the_shell_process_knows_better_than_what_is_printed_at_its_prompt() {
        let mut f = ShownFolder::default();
        f.looked(look("/a", true).unwrap());
        assert!(!f.told_in_shell(look("/a", true), "far", "/srv"));
        assert!(!f.told_in_shell(look("/a", true), "localhost", "/b"));
        assert_eq!(shown(&f), (None, "/a"));
    }

    #[test]
    fn without_a_process_to_ask_the_shell_is_believed() {
        let mut f = ShownFolder::default();
        assert!(!f.told_in_shell(None, "far", "/srv"));
        assert_eq!(f.get(), None);
        assert!(f.told_in_shell(None, "localhost", r"C:\work"));
        assert!(f.told_in_shell(None, "far", "/srv"));
        assert_eq!(shown(&f), (Some("far"), "/srv"));
        assert!(f.told_in_shell(None, &host_name(), r"C:\work"));
        assert_eq!(shown(&f), (None, r"C:\work"));
    }

    #[test]
    fn a_folder_over_ssh_is_never_the_local_home() {
        let home = dirs::home_dir().unwrap().to_string_lossy().into_owned();
        let mut f = ShownFolder::default();
        f.told_over_ssh("far", &home);
        assert_eq!(f.get().unwrap().label, home);
        f.looked(look(&home, true).unwrap());
        assert_eq!(f.get().unwrap().label, "~");
    }

    #[test]
    fn the_home_folder_is_a_tilde() {
        let homes = ["/home/ann".to_string(), "/data/ann/".to_string()];
        for (path, label) in [
            ("/home/ann", "~"),
            ("/home/ann/src", "~/src"),
            ("/data/ann/src", "~/src"),
            ("/home/anna", "/home/anna"),
            ("/home", "/home"),
            ("/home/an\u{e9}", "/home/an\u{e9}"),
        ] {
            assert_eq!(with_tilde(path, &homes), label);
        }
        assert_eq!(with_tilde("/etc", &["/".to_string()]), "/etc");
        let windows = [r"C:\Users\ann".to_string()];
        assert_eq!(with_tilde(r"C:\Users\ann\src", &windows), r"~\src");
    }

    #[test]
    fn this_computer_is_known_by_the_first_part_of_its_name() {
        for host in ["", "localhost", "desk", "DESK.local", "desk.example.com"] {
            assert!(is_this_computer(host, "desk.local"), "{host}");
        }
        assert!(!is_this_computer("desk2", "desk.local"));
        assert!(!is_this_computer("far", ""));
    }

    #[test]
    fn names_cannot_break_or_turn_the_text() {
        let f = Folder::on("fa\u{202e}r", "/a\nb/\u{1b}[31m/\u{2066}c\u{85}\u{2028}");
        assert_eq!(f.host.unwrap(), "fa\u{fffd}r");
        assert_eq!(f.path, "/a\u{fffd}b/\u{fffd}[31m/\u{fffd}c\u{fffd}\u{fffd}");
        assert_eq!(f.label, f.path);
        assert_eq!(Folder::here("/a\u{202e}b").label, "/a\u{fffd}b");
        assert_eq!(printable("/프로젝트/naïve ⚙"), "/프로젝트/naïve ⚙");
    }

    #[test]
    fn a_deleted_folder_has_its_own_name() {
        assert_eq!(without_deleted_mark("/a/b (deleted)"), "/a/b");
        assert_eq!(without_deleted_mark("/a/b"), "/a/b");
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn the_folder_of_a_process_can_be_read() {
        let own = std::env::current_dir().unwrap().canonicalize().unwrap();
        let read = folder_of_process(std::process::id()).expect("no folder");
        assert_eq!(std::path::Path::new(&read), own);
    }

    fn counted() -> (Arc<AtomicUsize>, impl Fn() + Send + 'static) {
        let count = Arc::new(AtomicUsize::new(0));
        let c = count.clone();
        let output = after_output(move || {
            c.fetch_add(1, Ordering::SeqCst);
        });
        (count, output)
    }

    #[test]
    fn output_that_settles_is_followed_by_one_look() {
        let (count, output) = counted();
        std::thread::sleep(SETTLE * 3);
        assert_eq!(count.load(Ordering::SeqCst), 0, "there was no output yet");
        for _ in 0..50 {
            output();
        }
        let deadline = Instant::now() + Duration::from_secs(20);
        while count.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(SETTLE * 5);
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn output_without_a_pause_is_looked_at_now_and_then() {
        let (count, output) = counted();
        let start = Instant::now();
        while start.elapsed() < MAX_WAIT * 4 {
            output();
            std::thread::sleep(Duration::from_millis(1));
        }
        let looks = count.load(Ordering::SeqCst);
        assert!((1..=4).contains(&looks), "{looks} looks");
    }
}

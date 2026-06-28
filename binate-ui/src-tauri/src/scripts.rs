//! Python script runner shared by the Tauri GUI and the `binate` CLI.
//!
//! Emits structured `ScriptEvent`s via a user-supplied callback so callers
//! can translate them to stdout (CLI) or Tauri events (GUI) without this
//! module depending on Tauri.

use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Outcome of a single script execution.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ScriptResult {
    pub file: String,
    pub passed: bool,
    pub exit_code: i32,
    pub duration_ms: u128,
}

/// Given the currently-running result and the stop-on-failure flag, decide
/// whether the batch loop should stop before the next script.
pub fn should_stop_after(result: &ScriptResult, stop_on_failure: bool) -> bool {
    stop_on_failure && !result.passed
}

/// Resolve a user-supplied script path to an absolute path. Relative paths are
/// resolved against the current working directory.
pub fn resolve_script_path(path: &Path) -> Result<PathBuf, String> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        let cwd = std::env::current_dir()
            .map_err(|e| format!("Could not get current directory: {}", e))?;
        Ok(cwd.join(path))
    }
}

/// Walk upward from `script_path`'s directory looking for a directory that
/// contains `binate/__init__.py` — that directory is what PYTHONPATH should
/// point at so `from binate import Binate` works without pip-installing
/// the package. Returns None if no such ancestor is found within 6 levels.
pub fn find_binate_python_parent(script_path: &Path) -> Option<PathBuf> {
    let mut cur = script_path.parent()?.to_path_buf();
    for _ in 0..6 {
        let candidate = cur.join("binate").join("__init__.py");
        if candidate.is_file() {
            return Some(cur);
        }
        cur = match cur.parent() {
            Some(p) => p.to_path_buf(),
            None => return None,
        };
    }
    None
}

/// Lifecycle event emitted while a single script runs.
#[derive(Debug, Clone)]
pub enum ScriptEvent {
    Stdout(String),
    Stderr(String),
}

/// Handle to a running script. Use [`ScriptHandle::wait`] to block for exit,
/// or [`ScriptHandle::stop`] to terminate it.
pub struct ScriptHandle {
    child: Child,
    stdout: Option<JoinHandle<()>>,
    stderr: Option<JoinHandle<()>>,
    started_at: Instant,
}

impl ScriptHandle {
    /// OS process id of the spawned python child.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Block until the script exits. Returns exit code (or 1 on wait failure).
    /// Joins the stdout/stderr reader threads so their events are fully drained.
    pub fn wait(mut self) -> i32 {
        let status = self.child.wait();
        if let Some(h) = self.stdout.take() {
            let _ = h.join();
        }
        if let Some(h) = self.stderr.take() {
            let _ = h.join();
        }
        status.ok().and_then(|s| s.code()).unwrap_or(1)
    }

    /// Milliseconds since spawn.
    pub fn duration_ms(&self) -> u128 {
        self.started_at.elapsed().as_millis()
    }

    /// Terminate the child process (SIGTERM → grace → SIGKILL on Unix).
    /// On a successful stop the caller should still invoke [`Self::wait`] to
    /// drain reader threads.
    pub fn stop(&mut self) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            let pid = self.child.id() as i32;
            unsafe {
                libc::kill(pid, libc::SIGTERM);
            }
            let deadline = Instant::now() + Duration::from_secs(1);
            while Instant::now() < deadline {
                match self.child.try_wait() {
                    Ok(Some(_)) => return Ok(()),
                    Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                    Err(e) => return Err(e),
                }
            }
            self.child.kill()
        }
        #[cfg(not(unix))]
        {
            self.child.kill()
        }
    }
}

/// Resolve the Python interpreter used to launch scripts. Probes candidate
/// commands by running `<cand> --version` and returns the first that succeeds
/// as a `(program, leading_args)` pair.
///
/// * Windows: prefer the `py -3` launcher (ships with the python.org
///   installer), then `python`, then `python3` — stock Windows has no
///   `python3` on PATH.
/// * Unix: prefer `python3`, falling back to `python`.
pub fn resolve_python() -> Option<(String, Vec<String>)> {
    #[cfg(windows)]
    let candidates: &[(&str, &[&str])] = &[("py", &["-3"]), ("python", &[]), ("python3", &[])];
    #[cfg(not(windows))]
    let candidates: &[(&str, &[&str])] = &[("python3", &[]), ("python", &[])];

    for (prog, args) in candidates {
        let mut probe = Command::new(prog);
        probe
            .args(*args)
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Ok(status) = probe.status() {
            if status.success() {
                return Some((
                    prog.to_string(),
                    args.iter().map(|s| s.to_string()).collect(),
                ));
            }
        }
    }
    None
}

/// Spawn a Python script. The provided callback is invoked on a background
/// reader thread for each stdout/stderr line. Callers must call
/// [`ScriptHandle::wait`] (or [`ScriptHandle::stop`] then `wait`) on the
/// returned handle to reap the process.
pub fn spawn_script<F>(
    script_path: &Path,
    socket_path: &str,
    on_event: F,
) -> Result<ScriptHandle, String>
where
    F: Fn(ScriptEvent) + Send + Sync + 'static,
{
    let absolute = resolve_script_path(script_path)?;
    if !absolute.exists() {
        return Err(format!("Script not found: {}", absolute.display()));
    }

    let (python, py_args) = resolve_python().ok_or_else(|| {
        #[cfg(windows)]
        {
            "Failed to find a Python interpreter (tried `py -3`, `python`, `python3`). \
             Install Python 3 and ensure it is on PATH."
                .to_string()
        }
        #[cfg(not(windows))]
        {
            "Failed to find a Python interpreter (tried `python3`, `python`). \
             Install Python 3 and ensure it is on PATH."
                .to_string()
        }
    })?;

    let mut cmd = Command::new(&python);
    cmd.args(&py_args)
        .arg(&absolute)
        .env("BINATE_SESSION_SOCKET", socket_path)
        .env("BINATE_SOCKET", socket_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    // Auto-discover a sibling `binate/__init__.py` so users running scripts
    // straight out of the repo don't have to `pip install -e` first. Walks
    // up from the script's directory looking for a `binate/__init__.py`
    // that would satisfy `from binate import Binate`.
    if let Some(pkg_parent) = find_binate_python_parent(&absolute) {
        let mut path_parts: Vec<PathBuf> = vec![pkg_parent];
        if let Ok(existing) = std::env::var("PYTHONPATH") {
            if !existing.is_empty() {
                for p in std::env::split_paths(&existing) {
                    path_parts.push(p);
                }
            }
        }
        if let Ok(joined) = std::env::join_paths(&path_parts) {
            cmd.env("PYTHONPATH", joined);
        }
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to launch {}: {}", python, e))?;

    let on_event = Arc::new(on_event);

    let stdout = child.stdout.take().map(|out| {
        let cb = on_event.clone();
        std::thread::spawn(move || {
            let reader = std::io::BufReader::new(out);
            for line in reader.lines().map_while(Result::ok) {
                cb(ScriptEvent::Stdout(line));
            }
        })
    });

    let stderr = child.stderr.take().map(|err| {
        let cb = on_event.clone();
        std::thread::spawn(move || {
            let reader = std::io::BufReader::new(err);
            for line in reader.lines().map_while(Result::ok) {
                cb(ScriptEvent::Stderr(line));
            }
        })
    });

    Ok(ScriptHandle {
        child,
        stdout,
        stderr,
        started_at: Instant::now(),
    })
}

/// Blocking spawn-and-wait. Used by the CLI; the GUI keeps the handle around
/// for a stop command instead.
pub fn execute_script<F>(script_path: &Path, socket_path: &str, on_event: F) -> i32
where
    F: Fn(ScriptEvent) + Send + Sync + 'static,
{
    match spawn_script(script_path, socket_path, on_event) {
        Ok(handle) => handle.wait(),
        Err(e) => {
            eprintln!("Error: {}", e);
            1
        }
    }
}

/// Options for [`run_batch`].
#[derive(Debug, Clone)]
pub struct BatchOptions {
    pub stop_on_failure: bool,
    pub delay_sec: f64,
}

/// Lifecycle event emitted while a batch of scripts runs.
#[derive(Debug, Clone)]
pub enum BatchEvent {
    /// Starting to spawn script at `index` (0-based) of `total`.
    ScriptStarted {
        index: usize,
        total: usize,
        file: String,
    },
    /// Forwarded stdout line from the script at `index`.
    ScriptStdout { index: usize, line: String },
    /// Forwarded stderr line from the script at `index`.
    ScriptStderr { index: usize, line: String },
    /// Script could not run (path resolution or file-exists failure).
    ScriptSkipped {
        index: usize,
        file: String,
        error: String,
    },
    /// A script finished (either ran to completion or was skipped).
    ScriptFinished { index: usize, result: ScriptResult },
    /// All scripts have finished (either because we ran through the list or
    /// because stop-on-failure / cancel triggered).
    BatchFinished {
        passed: usize,
        failed: usize,
        total_ran: usize,
    },
}

/// Run a batch of Python scripts sequentially. Returns the per-script results
/// in run order. The `cancel` flag is checked between scripts; if set, the
/// loop exits early (the currently-running script, if any, will still finish
/// its current line read before the loop notices).
pub fn run_batch<F>(
    files: &[PathBuf],
    socket_path: &str,
    options: &BatchOptions,
    cancel: &Arc<AtomicBool>,
    on_event: F,
) -> Vec<ScriptResult>
where
    F: Fn(BatchEvent) + Send + Sync + Clone + 'static,
{
    let total = files.len();
    let mut results: Vec<ScriptResult> = Vec::with_capacity(total);

    for (index, file) in files.iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            break;
        }

        let absolute = match resolve_script_path(file) {
            Ok(p) => p,
            Err(e) => {
                let result = ScriptResult {
                    file: file.display().to_string(),
                    passed: false,
                    exit_code: 1,
                    duration_ms: 0,
                };
                on_event(BatchEvent::ScriptSkipped {
                    index,
                    file: result.file.clone(),
                    error: e,
                });
                let stop = should_stop_after(&result, options.stop_on_failure);
                on_event(BatchEvent::ScriptFinished {
                    index,
                    result: result.clone(),
                });
                results.push(result);
                if stop {
                    break;
                }
                continue;
            }
        };
        let display = absolute.display().to_string();

        on_event(BatchEvent::ScriptStarted {
            index,
            total,
            file: display.clone(),
        });

        if !absolute.exists() {
            let result = ScriptResult {
                file: display.clone(),
                passed: false,
                exit_code: 1,
                duration_ms: 0,
            };
            on_event(BatchEvent::ScriptSkipped {
                index,
                file: display.clone(),
                error: format!("Script not found: {}", display),
            });
            let stop = should_stop_after(&result, options.stop_on_failure);
            on_event(BatchEvent::ScriptFinished {
                index,
                result: result.clone(),
            });
            results.push(result);
            if stop {
                break;
            }
            continue;
        }

        let index_for_cb = index;
        let on_line = on_event.clone();
        let start = Instant::now();
        let exit_code = execute_script(&absolute, socket_path, move |ev| match ev {
            ScriptEvent::Stdout(line) => on_line(BatchEvent::ScriptStdout {
                index: index_for_cb,
                line,
            }),
            ScriptEvent::Stderr(line) => on_line(BatchEvent::ScriptStderr {
                index: index_for_cb,
                line,
            }),
        });
        let duration_ms = start.elapsed().as_millis();
        let passed = exit_code == 0;
        let result = ScriptResult {
            file: display,
            passed,
            exit_code,
            duration_ms,
        };

        let stop = should_stop_after(&result, options.stop_on_failure);
        let is_last = index + 1 == total;

        on_event(BatchEvent::ScriptFinished {
            index,
            result: result.clone(),
        });
        results.push(result);

        if stop {
            break;
        }

        if !is_last && options.delay_sec > 0.0 && !cancel.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_secs_f64(options.delay_sec));
        }
    }

    let passed_count = results.iter().filter(|r| r.passed).count();
    let failed_count = results.iter().filter(|r| !r.passed).count();
    on_event(BatchEvent::BatchFinished {
        passed: passed_count,
        failed: failed_count,
        total_ran: results.len(),
    });

    results
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_result(passed: bool) -> ScriptResult {
        ScriptResult {
            file: "f.py".into(),
            passed,
            exit_code: if passed { 0 } else { 1 },
            duration_ms: 10,
        }
    }

    #[test]
    fn should_stop_after_respects_flag() {
        assert!(should_stop_after(&mk_result(false), true));
        assert!(!should_stop_after(&mk_result(false), false));
        assert!(!should_stop_after(&mk_result(true), true));
        assert!(!should_stop_after(&mk_result(true), false));
    }

    #[test]
    fn resolve_script_path_absolute_passthrough() {
        // Use a path absolute on the current platform — "/tmp/x.py" is not
        // absolute on Windows (absolute paths there carry a drive letter).
        let abs = std::env::temp_dir().join("binate-abs-x.py");
        assert!(abs.is_absolute());
        assert_eq!(resolve_script_path(&abs).unwrap(), abs);
    }

    #[test]
    fn find_binate_python_parent_picks_ancestor_with_package() {
        let tmp = std::env::temp_dir().join(format!("mt-pyparent-{}", std::process::id()));
        let pkg = tmp.join("python").join("binate");
        let examples = tmp.join("python").join("examples");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::create_dir_all(&examples).unwrap();
        std::fs::write(pkg.join("__init__.py"), "").unwrap();
        let script = examples.join("t.py");
        std::fs::write(&script, "").unwrap();

        let found = find_binate_python_parent(&script).unwrap();
        let expected = tmp.join("python");
        assert_eq!(
            found.canonicalize().unwrap(),
            expected.canonicalize().unwrap(),
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn find_binate_python_parent_none_when_no_sibling() {
        let tmp = std::env::temp_dir().join(format!("mt-pyparent-none-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let script = tmp.join("alone.py");
        std::fs::write(&script, "").unwrap();

        // Walking up from /tmp/mt-... isn't going to find a binate sibling.
        // (Assuming /tmp itself doesn't happen to have one.)
        assert!(find_binate_python_parent(&script).is_none());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn resolve_script_path_relative_joined_to_cwd() {
        let rel = PathBuf::from("foo.py");
        let resolved = resolve_script_path(&rel).unwrap();
        assert!(resolved.is_absolute());
        assert!(resolved.ends_with("foo.py"));
    }

    #[test]
    fn resolve_python_returns_known_candidate_when_present() {
        // Either no interpreter is installed (None — fine on a bare runner) or
        // the resolved program is one of our platform candidates.
        if let Some((prog, _args)) = resolve_python() {
            #[cfg(windows)]
            assert!(
                ["py", "python", "python3"].contains(&prog.as_str()),
                "unexpected interpreter: {prog}"
            );
            #[cfg(not(windows))]
            assert!(
                ["python3", "python"].contains(&prog.as_str()),
                "unexpected interpreter: {prog}"
            );
        }
    }

    #[test]
    fn spawn_missing_script_returns_err() {
        let result = spawn_script(
            Path::new("/tmp/this-file-definitely-does-not-exist-xyz.py"),
            "/tmp/dummy.sock",
            |_| {},
        );
        match result {
            Err(e) => assert!(e.contains("Script not found"), "got: {}", e),
            Ok(_) => panic!("expected Err"),
        }
    }

    /// These tests spawn a real Python interpreter via [`resolve_python`], so
    /// they run on every platform (Windows uses the `py`/`python` launcher).
    /// When no interpreter is installed (e.g. a CI runner without Python) they
    /// skip rather than fail — Python isn't a build dependency.
    fn python_or_skip(name: &str) -> bool {
        if resolve_python().is_none() {
            eprintln!("skipping {name}: no Python interpreter on PATH");
            return false;
        }
        true
    }

    #[test]
    fn execute_script_captures_stdout_and_exit_code() {
        if !python_or_skip("execute_script_captures_stdout_and_exit_code") {
            return;
        }
        let tmp = std::env::temp_dir().join(format!("mt-script-{}.py", std::process::id()));
        std::fs::write(
            &tmp,
            "import sys\nprint('hello')\nprint('err', file=sys.stderr)\nsys.exit(0)\n",
        )
        .unwrap();

        let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let lines_cb = lines.clone();
        let exit_code = execute_script(&tmp, "/tmp/dummy.sock", move |ev| match ev {
            ScriptEvent::Stdout(s) => lines_cb.lock().unwrap().push(format!("out:{}", s)),
            ScriptEvent::Stderr(s) => lines_cb.lock().unwrap().push(format!("err:{}", s)),
        });

        let _ = std::fs::remove_file(&tmp);
        assert_eq!(exit_code, 0);
        let got = lines.lock().unwrap().clone();
        assert!(got.iter().any(|l| l == "out:hello"), "got: {:?}", got);
        assert!(got.iter().any(|l| l == "err:err"), "got: {:?}", got);
    }

    #[test]
    fn execute_script_propagates_nonzero_exit_code() {
        if !python_or_skip("execute_script_propagates_nonzero_exit_code") {
            return;
        }
        let tmp = std::env::temp_dir().join(format!("mt-script-fail-{}.py", std::process::id()));
        std::fs::write(&tmp, "import sys\nsys.exit(3)\n").unwrap();
        let exit_code = execute_script(&tmp, "/tmp/dummy.sock", |_| {});
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(exit_code, 3);
    }

    #[test]
    fn run_batch_stops_on_first_failure() {
        if !python_or_skip("run_batch_stops_on_first_failure") {
            return;
        }
        let dir = std::env::temp_dir();
        let pass = dir.join(format!("mt-batch-pass-{}.py", std::process::id()));
        let fail = dir.join(format!("mt-batch-fail-{}.py", std::process::id()));
        let never = dir.join(format!("mt-batch-never-{}.py", std::process::id()));
        std::fs::write(&pass, "import sys\nsys.exit(0)\n").unwrap();
        std::fs::write(&fail, "import sys\nsys.exit(1)\n").unwrap();
        std::fs::write(&never, "import sys\nsys.exit(0)\n").unwrap();

        let files = vec![pass.clone(), fail.clone(), never.clone()];
        let events = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let events_cb = events.clone();
        let cancel = Arc::new(AtomicBool::new(false));

        let results = run_batch(
            &files,
            "/tmp/dummy.sock",
            &BatchOptions {
                stop_on_failure: true,
                delay_sec: 0.0,
            },
            &cancel,
            move |ev| {
                if let BatchEvent::ScriptStarted { index, .. } = &ev {
                    events_cb.lock().unwrap().push(format!("started:{}", index));
                }
            },
        );

        let _ = std::fs::remove_file(&pass);
        let _ = std::fs::remove_file(&fail);
        let _ = std::fs::remove_file(&never);

        // Should have run scripts 0 and 1 but not 2.
        assert_eq!(results.len(), 2);
        assert!(results[0].passed);
        assert!(!results[1].passed);
        let evs = events.lock().unwrap().clone();
        assert_eq!(evs, vec!["started:0".to_string(), "started:1".to_string()]);
    }

    #[test]
    fn run_batch_continues_on_failure_when_flag_off() {
        if !python_or_skip("run_batch_continues_on_failure_when_flag_off") {
            return;
        }
        let dir = std::env::temp_dir();
        let fail = dir.join(format!("mt-batch-fail2-{}.py", std::process::id()));
        let pass = dir.join(format!("mt-batch-pass2-{}.py", std::process::id()));
        std::fs::write(&fail, "import sys\nsys.exit(1)\n").unwrap();
        std::fs::write(&pass, "import sys\nsys.exit(0)\n").unwrap();
        let files = vec![fail.clone(), pass.clone()];
        let cancel = Arc::new(AtomicBool::new(false));
        let results = run_batch(
            &files,
            "/tmp/dummy.sock",
            &BatchOptions {
                stop_on_failure: false,
                delay_sec: 0.0,
            },
            &cancel,
            |_| {},
        );
        let _ = std::fs::remove_file(&fail);
        let _ = std::fs::remove_file(&pass);
        assert_eq!(results.len(), 2);
        assert!(!results[0].passed);
        assert!(results[1].passed);
    }

    #[test]
    fn run_batch_skips_missing_file() {
        let missing = PathBuf::from("/tmp/mt-nope-does-not-exist-abc.py");
        let files = vec![missing.clone()];
        let cancel = Arc::new(AtomicBool::new(false));
        let results = run_batch(
            &files,
            "/tmp/dummy.sock",
            &BatchOptions {
                stop_on_failure: false,
                delay_sec: 0.0,
            },
            &cancel,
            |_| {},
        );
        assert_eq!(results.len(), 1);
        assert!(!results[0].passed);
        assert_eq!(results[0].exit_code, 1);
    }

    #[test]
    fn run_batch_cancel_stops_before_next_script() {
        if !python_or_skip("run_batch_cancel_stops_before_next_script") {
            return;
        }
        let dir = std::env::temp_dir();
        let pass1 = dir.join(format!("mt-batch-c1-{}.py", std::process::id()));
        let pass2 = dir.join(format!("mt-batch-c2-{}.py", std::process::id()));
        std::fs::write(&pass1, "import sys\nsys.exit(0)\n").unwrap();
        std::fs::write(&pass2, "import sys\nsys.exit(0)\n").unwrap();
        let files = vec![pass1.clone(), pass2.clone()];
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_cb = cancel.clone();
        let results = run_batch(
            &files,
            "/tmp/dummy.sock",
            &BatchOptions {
                stop_on_failure: false,
                delay_sec: 0.0,
            },
            &cancel,
            move |ev| {
                if matches!(ev, BatchEvent::ScriptFinished { index: 0, .. }) {
                    cancel_cb.store(true, Ordering::SeqCst);
                }
            },
        );
        let _ = std::fs::remove_file(&pass1);
        let _ = std::fs::remove_file(&pass2);
        assert_eq!(results.len(), 1);
        assert!(results[0].passed);
    }
}

//! `bothwire router` and the router of the app.
#![cfg(unix)]

mod fake_session;

use app_lib::app_control_server::{AppControlDeps, AppControlServer};
use app_lib::profiles::ProfileStore;
use app_lib::router::RouterEngine;
use fake_session::{serve, stderr, World};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixListener;
use std::process::{Child, ChildStdout, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const A_TO_B: &str = "A\u{2192}B";
const B_TO_A: &str = "B\u{2192}A";

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stdout_json(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {out:?}"))
}

#[test]
fn the_controls_reach_the_router_of_the_app() {
    for (command, sent, said) in [
        ("stop", "router_stop", "Router stopped.\n"),
        ("pause", "router_pause", "Router paused.\n"),
        ("resume", "router_resume", "Router resumed.\n"),
        (
            "emergency-stop",
            "router_emergency_stop",
            "Router stopped.\n",
        ),
        ("clear", "router_clear", "Traffic log cleared.\n"),
    ] {
        let world = World::new(&[], None);
        let app = serve(&world.socket("app"), json!({}));
        let out = world.cli(&["router", command]);
        assert!(out.status.success(), "{command}: {}", stderr(&out));
        assert_eq!(stdout(&out), said);

        let out = world.cli(&["router", command, "--json"]);
        assert!(out.status.success(), "{command}: {}", stderr(&out));
        assert_eq!(stdout_json(&out), json!({"ok": true}));

        assert_eq!(*app.lock().unwrap(), vec![json!({"cmd": sent}); 2]);
    }
}

#[test]
fn without_the_app_every_command_fails_and_says_why() {
    let world = World::new(&[], None);
    let check = |when: &str| {
        for command in [
            "stop",
            "pause",
            "resume",
            "emergency-stop",
            "clear",
            "status",
            "traffic",
        ] {
            let out = world.cli(&["router", command]);
            assert_eq!(out.status.code(), Some(1), "{when}: {command}");
            let error = stderr(&out);
            assert!(error.contains("app is not running"), "{when}: {error}");
            assert!(error.contains("Ctrl+C"), "{when}: {error}");

            let out = world.cli(&["router", command, "--json"]);
            assert_eq!(out.status.code(), Some(1), "{when}: {command}");
            let answer = stdout_json(&out);
            assert_eq!(answer["ok"], false);
            let error = answer["error"].as_str().unwrap();
            assert!(error.contains("app is not running"), "{when}: {error}");
            assert!(error.contains("Ctrl+C"), "{when}: {error}");
        }
    };
    check("no socket");
    // What an app that was killed leaves behind.
    drop(UnixListener::bind(world.socket("app")).unwrap());
    check("stale socket");
}

/// The app's own server, with a router that was never started.
fn real_app(world: &World) -> AppControlServer {
    let mut deps = AppControlDeps::read_only(
        Arc::default(),
        Arc::default(),
        Arc::new(Mutex::new(ProfileStore::new())),
    );
    deps.router_engine = Some(Arc::new(Mutex::new(RouterEngine::new())));
    let mut server = AppControlServer::with_path(world.socket("app").to_str().unwrap());
    server.start(Arc::new(deps));
    server
}

#[test]
fn an_error_from_the_app_reaches_the_user() {
    let world = World::new(&[], None);
    let _app = real_app(&world);
    for command in ["pause", "resume"] {
        let out = world.cli(&["router", command]);
        assert_eq!(out.status.code(), Some(1), "{command}");
        assert_eq!(stderr(&out), "Error: No router is running\n");
        assert_eq!(stdout(&out), "");

        let out = world.cli(&["router", command, "--json"]);
        assert_eq!(out.status.code(), Some(1), "{command}");
        assert_eq!(
            stdout_json(&out),
            json!({"ok": false, "error": "No router is running"})
        );
    }
}

#[test]
fn status_shows_what_the_app_sends() {
    let world = World::new(&[], None);
    let app = real_app(&world);
    let shown = stdout(&world.cli(&["router", "status"]));
    assert!(shown.starts_with("State:      Idle\n"), "{shown}");
    let answer = stdout_json(&world.cli(&["router", "status", "--json"]));
    assert_eq!(answer["status"]["state"]["state"], "Idle");
    drop(app);

    // The same form, with something in every field.
    let mut status = answer["status"].clone();
    for (field, value) in [
        (
            "state",
            json!({"state": "Error", "message": "A->B write error"}),
        ),
        ("port_a", json!("/dev/a")),
        ("port_b", json!("/dev/b")),
        ("bytes_a_to_b", json!(12)),
        ("bytes_b_to_a", json!(34)),
        ("entry_count", json!(5)),
    ] {
        assert!(status.get(field).is_some(), "the app sends no {field}");
        status[field] = value;
    }
    serve(&world.socket("app"), json!({"status": status}));
    assert_eq!(
        stdout(&world.cli(&["router", "status"])),
        "State:      Error: A->B write error\n\
         Port A:     /dev/a\n\
         Port B:     /dev/b\n\
         A\u{2192}B:       12 bytes\n\
         B\u{2192}A:       34 bytes\n\
         Entries:    5\n"
    );
}

#[derive(Default)]
struct Log {
    entries: Vec<Value>,
    next_index: u64,
    /// Added while the app answers: counted in `next_index`, not yet in `entries`.
    late: Option<Value>,
}

/// The app's `router_traffic`, with a log that a test fills.
struct Traffic {
    log: Arc<Mutex<Log>>,
    running: Arc<AtomicBool>,
    server: Option<std::thread::JoinHandle<()>>,
}

impl Traffic {
    fn serve(world: &World) -> Self {
        let path = world.socket("app");
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let log: Arc<Mutex<Log>> = Arc::default();
        let running = Arc::new(AtomicBool::new(true));
        let (served, keep_going) = (log.clone(), running.clone());
        let server = std::thread::spawn(move || {
            while keep_going.load(Ordering::SeqCst) {
                let Ok((mut stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                stream.set_nonblocking(false).unwrap();
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                let Ok(command) = serde_json::from_str::<Value>(&line) else {
                    continue; // only looked whether someone listens
                };
                assert_eq!(command["cmd"], "router_traffic");
                let since = command["since"].as_u64().unwrap_or(0);
                let mut log = served.lock().unwrap();
                let mut entries = log.entries.clone();
                entries.retain(|e| e["index"].as_u64().unwrap() >= since);
                let answer = json!({
                    "ok": true, "count": entries.len(), "entries": entries,
                    "next_index": log.next_index, "truncated": false,
                });
                let late = log.late.take();
                log.entries.extend(late);
                let _ = writeln!(stream, "{answer}");
            }
        });
        Self {
            log,
            running,
            server: Some(server),
        }
    }

    fn entry(log: &mut Log, direction: &str, text: &str) -> Value {
        let hex: Vec<_> = text.bytes().map(|b| format!("{b:02X}")).collect();
        log.next_index += 1;
        json!({
            "direction": direction, "hex": hex.join(" "), "ascii": text,
            "length": text.len(), "timestamp": 3661.5, "index": log.next_index - 1,
        })
    }

    fn add(&self, direction: &str, text: &str) {
        let mut log = self.log.lock().unwrap();
        let entry = Self::entry(&mut log, direction, text);
        log.entries.push(entry);
    }

    fn add_late(&self, direction: &str, text: &str) {
        let mut log = self.log.lock().unwrap();
        let entry = Self::entry(&mut log, direction, text);
        log.late = Some(entry);
    }

    fn clear(&self) {
        self.log.lock().unwrap().entries.clear();
    }
}

impl Drop for Traffic {
    fn drop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        let _ = self.server.take().unwrap().join();
    }
}

/// The text of each entry in `router traffic` output, which ends its line.
fn texts(out: &Output) -> Vec<String> {
    let last = |l: &str| l.rsplit(' ').next().unwrap().to_string();
    stdout(out).lines().map(last).collect()
}

#[test]
fn direction_shows_one_direction_and_the_limit_counts_what_is_shown() {
    let world = World::new(&[], None);
    let app = Traffic::serve(&world);
    app.add(B_TO_A, "b0");
    app.add(A_TO_B, "a1");
    app.add(B_TO_A, "b2");
    app.add(A_TO_B, "a3");
    app.add(A_TO_B, "a4");

    let out = world.cli(&["router", "traffic", "--direction", "a2b", "--limit", "1"]);
    assert_eq!(stdout(&out), "01:01:01.500 A\u{2192}B 61 31  a1\n");

    let cases: [(&[&str], &[&str], u64, bool); 6] = [
        (&[], &["b0", "a1", "b2", "a3", "a4"], 5, false),
        (&["--direction", "a2b"], &["a1", "a3", "a4"], 5, false),
        (&["--direction", "B2A"], &["b0", "b2"], 5, false),
        (
            &["--direction", "a2b", "--limit", "2"],
            &["a1", "a3"],
            4,
            true,
        ),
        (
            &["--direction", "b2a", "--limit", "2"],
            &["b0", "b2"],
            5,
            false,
        ),
        (&["--limit", "3"], &["b0", "a1", "b2"], 3, true),
    ];
    for (options, expected, next_index, truncated) in cases {
        let args = [&["router", "traffic"], options].concat();
        assert_eq!(texts(&world.cli(&args)), expected, "{options:?}");
        // Until nothing is missing, also when following.
        if options.contains(&"--limit") {
            let out = world.cli(&[&args[..], &["--follow"]].concat());
            assert!(out.status.success(), "{}", stderr(&out));
            assert_eq!(texts(&out), expected, "{options:?} --follow");
        }

        let answer = stdout_json(&world.cli(&[&args[..], &["--json"]].concat()));
        let entries = answer["entries"].as_array().unwrap();
        let shown: Vec<_> = entries.iter().map(|e| e["ascii"].clone()).collect();
        assert_eq!(shown, expected, "{options:?}");
        assert_eq!(answer["count"], expected.len());
        assert_eq!(answer["next_index"], next_index, "{options:?}");
        assert_eq!(answer["truncated"], truncated, "{options:?}");
    }

    let none = world.cli(&["router", "traffic", "--limit", "0"]);
    assert_eq!(stdout(&none), "No traffic entries.\n");
    let wrong = world.cli(&["router", "traffic", "--direction", "both"]);
    assert_eq!(wrong.status.code(), Some(2));
    assert!(stderr(&wrong).contains("a2b, b2a"), "{}", stderr(&wrong));
}

/// A running `router traffic --follow`, ended with the test.
struct Follow {
    child: Child,
    lines: std::io::Lines<BufReader<ChildStdout>>,
}

impl Follow {
    fn start(world: &World, options: &[&str]) -> Self {
        let mut child = world
            .command(env!("CARGO_BIN_EXE_bothwire"))
            .args(["router", "traffic", "--follow"])
            .args(options)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        Self { child, lines }
    }

    fn line(&mut self) -> String {
        self.lines.next().expect("it ended").unwrap()
    }

    /// The rest of the output, the errors and the exit code.
    fn end(&mut self) -> (Vec<String>, String, Option<i32>) {
        let rest = self.lines.by_ref().map(Result::unwrap).collect();
        let mut errors = String::new();
        let mut stderr = self.child.stderr.take().unwrap();
        stderr.read_to_string(&mut errors).unwrap();
        (rest, errors, self.child.wait().unwrap().code())
    }

    fn interrupt(&mut self) -> (Vec<String>, String, Option<i32>) {
        unsafe { libc::kill(self.child.id() as i32, libc::SIGINT) };
        self.end()
    }
}

impl Drop for Follow {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn follow_prints_every_entry_once_until_ctrl_c() {
    let world = World::new(&[], None);
    let app = Traffic::serve(&world);
    app.add(A_TO_B, "before");
    let mut follow = Follow::start(&world, &[]);
    assert_eq!(
        follow.line(),
        "01:01:01.500 A\u{2192}B 62 65 66 6F 72 65  before"
    );
    // The first answer that counts "late" does not have it.
    app.add_late(B_TO_A, "late");
    assert!(follow.line().ends_with("  late"));
    app.add(A_TO_B, "one");
    app.add(A_TO_B, "two");
    assert!(follow.line().ends_with("  one"));
    assert!(follow.line().ends_with("  two"));
    app.clear();
    app.add(B_TO_A, "cleared");
    assert!(follow.line().ends_with("  cleared"));

    // Long enough for a repeat to show.
    std::thread::sleep(Duration::from_millis(600));
    let (rest, _, code) = follow.interrupt();
    assert_eq!(rest, Vec::<String>::new());
    assert_eq!(code, Some(0));
}

#[test]
fn follow_with_json_prints_one_object_per_line() {
    let world = World::new(&[], None);
    let app = Traffic::serve(&world);
    app.add(A_TO_B, "a0");
    app.add(B_TO_A, "b1");
    let mut follow = Follow::start(&world, &["--json", "--direction", "b2a"]);
    let mut event = || serde_json::from_str::<Value>(&follow.line()).unwrap();
    assert_eq!(
        event(),
        json!({"event": "traffic", "data": {
            "direction": B_TO_A, "hex": "62 31", "ascii": "b1",
            "length": 2, "timestamp": 3661.5, "index": 1,
        }})
    );
    app.add(A_TO_B, "a2");
    app.add(B_TO_A, "b3");
    assert_eq!(event()["data"]["ascii"], "b3");

    drop(app);
    let (rest, _, code) = follow.end();
    assert_eq!(code, Some(1));
    assert_eq!(rest.len(), 1, "{rest:?}");
    let error: Value = serde_json::from_str(&rest[0]).unwrap();
    assert_eq!(
        error,
        json!({"ok": false, "error": "The Bothwire app is not running."})
    );
}

#[test]
fn follow_ends_with_a_message_when_the_app_does() {
    let world = World::new(&[], None);
    let app = Traffic::serve(&world);
    app.add(A_TO_B, "a0");
    let mut follow = Follow::start(&world, &[]);
    follow.line();
    drop(app);
    let (rest, errors, code) = follow.end();
    assert_eq!(rest, Vec::<String>::new());
    assert!(errors.contains("app is not running"), "{errors}");
    assert_eq!(code, Some(1));
}

/// The app may be busy, for example while its router opens the ports.
#[test]
fn ctrl_c_ends_follow_while_the_app_does_not_answer() {
    let world = World::new(&[], None);
    let app = UnixListener::bind(world.socket("app")).unwrap();
    let mut follow = Follow::start(&world, &[]);
    let (asked, _) = app.accept().unwrap();
    BufReader::new(&asked)
        .read_line(&mut String::new())
        .unwrap();
    let start = Instant::now();
    let (_, errors, code) = follow.interrupt();
    assert_eq!(code, Some(0), "{errors}");
    assert!(start.elapsed() < Duration::from_secs(5), "{errors}");
}

/// The numbers of another app start at 0 again.
#[test]
fn follow_continues_with_an_app_that_was_restarted() {
    let world = World::new(&[], None);
    let app = Traffic::serve(&world);
    app.add(A_TO_B, "a0");
    app.add(A_TO_B, "a1");
    let mut follow = Follow::start(&world, &[]);
    follow.line();
    follow.line();
    *app.log.lock().unwrap() = Log::default();
    app.add(A_TO_B, "new");
    assert!(follow.line().ends_with("  new"));
}

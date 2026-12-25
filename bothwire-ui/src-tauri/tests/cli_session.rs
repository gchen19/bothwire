//! What `bothwire` asks a session to do, seen from the session.
#![cfg(unix)]

mod fake_session;

use fake_session::{serve, stderr, World, A, B};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::os::unix::process::CommandExt;
use std::process::{Output, Stdio};
use std::time::{Duration, Instant};

/// The bytes a `send` or `send_hex` asks for, as the session reads them.
fn bytes(command: &Value) -> Vec<u8> {
    let data = command["data"].as_str().unwrap();
    match command["cmd"].as_str().unwrap() {
        "send" => data.as_bytes().to_vec(),
        "send_hex" => data
            .split_whitespace()
            .map(|h| u8::from_str_radix(h, 16).unwrap())
            .collect(),
        other => panic!("{other}"),
    }
}

/// gh #409: `\\xC6` used to go out as C3 86.
#[test]
fn a_hex_escape_is_one_byte_from_the_cli_and_the_mcp_server() {
    let high: String = (0x80..=0xFF).map(|b| format!("\\x{b:02X}")).collect();
    let cases: [(&str, Vec<u8>); 5] = [
        (&high, (0x80..=0xFF).collect()),
        // One send, whatever is mixed in it.
        ("\u{e9}\\xC6\\r\\n", b"\xC3\xA9\xC6\r\n".to_vec()),
        ("\u{e9}\\x41\\0\\q", b"\xC3\xA9A\0\\q".to_vec()),
        ("\\xC3\\xA9", b"\xC3\xA9".to_vec()),
        ("AT\\r", b"AT\r".to_vec()),
    ];
    for (text, expected) in cases {
        let world = World::new(&[A], None);
        let out = world.cli(&["send", text]);
        assert!(out.status.success(), "{}", stderr(&out));
        world.mcp_call("serial_send", json!({"data": text}));
        world.mcp_call("serial_command", json!({"command": text, "ending": ""}));
        let sent: Vec<_> = world.commands(A).iter().map(bytes).collect();
        assert_eq!(sent, vec![expected; 3], "{text}");
    }
}

#[test]
fn text_is_still_sent_as_text() {
    // Any session understands that, and the activity log reads better.
    let world = World::new(&[A], None);
    world.cli(&["send", "caf\u{e9}\\r"]);
    world.cli(&["send", "--raw", "\\xC6"]);
    assert_eq!(
        world.commands(A),
        [
            json!({"cmd": "send", "data": "caf\u{e9}\r"}),
            json!({"cmd": "send", "data": "\\xC6"}),
        ]
    );
}

#[test]
fn receive_waits_for_what_came_after_the_last_send() {
    // gh #408: an `OK` from before the send used to end the wait.
    for flag in ["--wait-for", "--wait-for-regex"] {
        let world = World::new(&[A], None);
        let out = world.cli(&["receive", flag, "OK"]);
        assert!(out.status.success(), "{}", stderr(&out));
        assert_eq!(world.commands(A)[0]["since_send"], true, "{flag}");

        let world = World::new(&[A], None);
        let out = world.cli(&["receive", flag, "OK", "--whole-buffer"]);
        assert!(out.status.success(), "{}", stderr(&out));
        assert_eq!(world.commands(A)[0]["since_send"], false, "{flag}");
    }
}

/// With the app running, `bothwire direct` passes on what its terminal sends. The
/// session has to know, to tell the terminal's own answers from a send.
#[test]
fn typing_in_direct_is_marked_as_typed() {
    let world = World::new(&[A], None);
    serve(&world.socket("app"), json!({"session_id": A}));
    let mut command = world.command(env!("CARGO_BIN_EXE_bothwire"));
    command
        .args(["direct", PORT])
        .stdin(Stdio::piped())
        .stderr(Stdio::null());
    // No controlling terminal: raw mode is not for the one that runs the tests.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        })
    };
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(b"\x1b[24;3R").unwrap();
    let sent = || {
        let commands = world.commands(A);
        commands.into_iter().find(|c| c["cmd"] == "send_hex")
    };
    let end = Instant::now() + Duration::from_secs(10);
    while sent().is_none() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();
    let sent = sent().expect("nothing was passed on");
    assert_eq!(bytes(&sent), b"\x1b[24;3R");
    assert_eq!(sent["typed"], true);
}

const PORT: &str = "/dev/ttyFAKE0";

/// gh #433: in a session without the app nobody can continue the script. It must not
/// even ask, because the session of v0.1.0 never answers.
#[test]
fn a_breakpoint_without_the_app_ends_the_script() {
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../python/examples/at_modem_test.py"
    );
    let mut world = World::new(&[], None);
    world.add_background(A, PORT, None);
    let out = world.cli(&["script", "run", script]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("breakpoint() needs the Bothwire app"),
        "{}",
        stderr(&out)
    );
    let commands = world.commands(A);
    assert!(commands.iter().any(|c| c["cmd"] == "log"));
    assert!(commands.iter().all(|c| c["cmd"] != "breakpoint"));

    // In the app it is asked for as before.
    let world = World::new(&[A], None);
    world.cli(&["script", "run", script]);
    let commands = world.commands(A);
    assert!(commands.iter().any(|c| c["cmd"] == "breakpoint"));
}

/// What `bothwire follow` does with these lines from the session. The last one is
/// an error, which ends it.
fn follow(args: &[&str], lines: &[Value]) -> Output {
    let world = World::new(&[], None);
    let listener = UnixListener::bind(world.socket(A)).unwrap();
    let mut child = world
        .command(env!("CARGO_BIN_EXE_bothwire"))
        .args(["follow", "--session", A])
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Any connection may be a look at whether the session is alive.
    let (stream, asked) = listener
        .incoming()
        .flatten()
        .find_map(|stream| {
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            line.contains("subscribe").then_some((stream, line))
        })
        .unwrap();
    let channel = args[0].trim_start_matches('-');
    assert!(asked.contains(&format!(r#"["{channel}"]"#)), "{asked}");
    let lines: String = lines.iter().map(|line| format!("{line}\n")).collect();
    (&stream).write_all(lines.as_bytes()).unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while child.try_wait().unwrap().is_none() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    child.wait_with_output().unwrap()
}

/// gh #433
#[test]
fn follow_shows_what_scripts_log() {
    let log = json!({"event": "script-log", "data": {"level": "pass", "text": "it works"}});
    // The session's own error ends it, as from a version without this channel.
    let refused = json!({"ok": false, "error": "Invalid channels: script-log"});
    let out = follow(&["--script-log"], &[log, refused]);
    assert_eq!(out.stdout, b"[script:pass] it works\n");
    assert!(stderr(&out).contains("Error: Invalid channels"));
    assert_eq!(out.status.code(), Some(1));
}

/// gh #456
#[test]
fn follow_says_how_many_events_are_missing() {
    let lines = [
        json!({"event": "rx", "data": {"text": "before "}}),
        json!({"event": "dropped", "data": {"count": 12}}),
        json!({"event": "rx", "data": {"text": "after"}}),
        json!({"ok": false, "error": "the end"}),
    ];
    let out = follow(&["--rx"], &lines);
    assert_eq!(out.stdout, b"before after");
    assert!(stderr(&out).contains("\n[12 events are missing here"));

    let out = follow(&["--rx", "--json"], &lines);
    let printed = String::from_utf8(out.stdout).unwrap();
    let printed: Vec<Value> = printed
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(printed, lines);
}

fn stdout_json(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {out:?}"))
}

fn was_shut_down(world: &World, id: &str) -> bool {
    world.commands(id).iter().any(|c| c["cmd"] == "shutdown")
}

/// gh #410
#[test]
fn close_stops_a_background_session_without_the_app() {
    for target in [A, PORT] {
        let mut world = World::new(&[], None);
        world.add_background(A, PORT, Some(Duration::from_millis(400)));
        world.add_background(B, "/dev/ttyFAKE1", Some(Duration::ZERO));

        let out = world.cli(&["sessions", "close", target]);
        assert!(out.status.success(), "{target}: {}", stderr(&out));
        assert_eq!(out.stdout, b"session closed\n");
        assert!(!world.socket(A).exists(), "returned before it was gone");
        assert!(!was_shut_down(&world, B));
    }

    let mut world = World::new(&[], None);
    world.add_background(A, PORT, Some(Duration::ZERO));
    let out = world.cli(&["sessions", "close", PORT, "--json"]);
    // What the app answers.
    assert_eq!(stdout_json(&out), json!({"ok": true, "closed": A}));
}

#[test]
fn close_says_so_when_there_is_no_such_session() {
    let mut world = World::new(&[], None);
    world.add_background(A, PORT, Some(Duration::ZERO));
    for target in [B, "/dev/ttyNONE"] {
        let out = world.cli(&["sessions", "close", target]);
        assert_eq!(out.status.code(), Some(1));
        let err = stderr(&out);
        assert!(err.contains(target), "{err}");
        assert!(err.contains(A) && err.contains(PORT), "{err}");

        let out = world.cli(&["sessions", "close", target, "--json"]);
        assert_eq!(out.status.code(), Some(1));
        let answer = stdout_json(&out);
        assert_eq!(answer["ok"], false);
        assert!(answer["error"].as_str().unwrap().contains(target));
    }
    assert!(!was_shut_down(&world, A));
}

#[test]
fn close_by_port_mentions_a_session_that_does_not_answer() {
    // It can't say which port it has: a stuck send keeps it from answering.
    for app_runs in [false, true] {
        let world = World::new(&[], None);
        let _busy = UnixListener::bind(world.socket(A)).unwrap();
        if app_runs {
            serve(&world.socket("app"), json!({}));
        }
        let out = world.cli(&["sessions", "close", PORT]);
        assert_eq!(out.status.code(), Some(1));
        let err = stderr(&out);
        assert!(err.contains(PORT) && err.contains(A), "{err}");
        assert!(err.contains("try again"), "{err}");
    }
}

#[test]
fn close_gives_up_on_a_session_that_does_not_stop() {
    let mut world = World::new(&[], None);
    world.add_background(A, PORT, None);
    let out = world.cli(&["sessions", "close", A]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("4242"), "{}", stderr(&out));
}

#[test]
fn a_session_of_the_app_is_closed_by_the_app_only() {
    // A is a session of the app: `World::new` makes it say so. B is not.
    let mut world = World::new(&[A], None);
    let app = serve(&world.socket("app"), json!({"closed": A}));
    world.add_background(B, PORT, Some(Duration::ZERO));
    for target in [A, "/dev/fake-a"] {
        let out = world.cli(&["sessions", "close", target]);
        assert!(out.status.success(), "{target}: {}", stderr(&out));
        let asked = app.lock().unwrap().pop().unwrap();
        assert_eq!(asked, json!({"cmd": "close_session", "session_id": A}));
    }
    assert!(!was_shut_down(&world, A));

    // The background session beside the app is not the app's to close.
    let out = world.cli(&["sessions", "close", PORT]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(was_shut_down(&world, B));
    assert!(app.lock().unwrap().is_empty());

    // Its app doesn't answer: still no reason to shut it down from outside.
    let world = World::new(&[A], None);
    let out = world.cli(&["sessions", "close", A]);
    assert_eq!(out.status.code(), Some(1));
    assert!(!was_shut_down(&world, A));
}

#[test]
fn list_without_the_app_has_the_same_form_as_with_it() {
    let mut world = World::new(&[], None);
    world.add_background(A, PORT, None);
    let listed = stdout_json(&world.cli(&["sessions", "list", "--json"]));
    assert_eq!(
        listed,
        json!({"ok": true, "sessions": [{
            "id": A, "type": "serial", "name": PORT, "port": PORT, "baud": 9600,
            "connected": true, "selected": true, "socket_path": world.socket(A),
            "host": "direct", "pid": 4242,
        }]})
    );
    let table = world.cli(&["sessions", "list"]).stdout;
    let table = String::from_utf8(table).unwrap();
    assert!(
        table.starts_with("    ID       TYPE       NAME\n"),
        "{table}"
    );
    assert!(table.contains(PORT), "{table}");

    // With two there is no default, as in the app.
    world.add_background(B, "/dev/ttyFAKE1", None);
    let listed = stdout_json(&world.cli(&["sessions", "list", "--json"]));
    let sessions = listed["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 2);
    assert!(sessions.iter().all(|s| s["selected"] == false), "{listed}");
}

//! Which session a client drives when it names none (gh #357).
//!
//! `bothwire send` once took the first session socket it found, and the MCP
//! write tools whatever session the app had selected, so with two devices open
//! the bytes could reach the one nobody meant.
#![cfg(unix)]

mod fake_session;

use fake_session::{stderr, World, A, B, C};
use serde_json::{json, Value};

#[test]
fn cli_send_goes_to_the_session_the_app_has_selected() {
    // Each in turn, so "the first socket" cannot pass by luck.
    for selected in [A, B, C] {
        let world = World::new(&[A, B, C], Some(json!(selected)));
        let out = world.cli_send(&[]);
        assert!(out.status.success(), "{}", stderr(&out));
        assert_eq!(world.written_to(), [selected]);
    }
}

#[test]
fn cli_send_refuses_when_the_selected_session_has_no_socket() {
    let world = World::new(&[A], Some(json!(B)));
    let out = world.cli_send(&[]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("Local Shell"), "{}", stderr(&out));
    assert!(world.written_to().is_empty());
}

#[test]
fn cli_send_without_a_selection_needs_exactly_one_session() {
    for selected in [Some(Value::Null), None] {
        let world = World::new(&[A], selected.clone());
        let out = world.cli_send(&[]);
        assert!(out.status.success(), "{}", stderr(&out));
        assert_eq!(world.written_to(), [A]);

        let world = World::new(&[A, B], selected);
        let out = world.cli_send(&[]);
        assert!(!out.status.success());
        let err = stderr(&out);
        assert!(err.contains(A) && err.contains(B), "{err}");
        assert!(err.contains("--session"), "{err}");
        assert!(world.written_to().is_empty());

        let out = world.cli_send(&["--session", B]);
        assert!(out.status.success(), "{}", stderr(&out));
        assert_eq!(world.written_to(), [B]);
    }
}

#[test]
fn mcp_writes_without_an_id_need_exactly_one_session() {
    let writes = [
        ("serial_command", json!({"command": "reboot"})),
        ("serial_send", json!({"data": "reboot"})),
        ("send_break", json!({})),
        ("modem_set", json!({"signal": "dtr", "enabled": false})),
    ];
    for (tool, args) in writes {
        // The user is on A. The agent must not drive it by leaving out an id.
        let world = World::new(&[A, B], Some(json!(A)));
        let err = world.mcp_call(tool, args.clone());
        assert!(err.contains(A) && err.contains(B), "{tool}: {err}");
        assert!(err.contains("/dev/fake-b"), "{tool}: {err}");
        assert!(world.written_to().is_empty(), "{tool} wrote anyway");

        let mut named = args.clone();
        named["session_id"] = json!(B);
        world.mcp_call(tool, named);
        assert_eq!(world.written_to(), [B], "{tool}");

        // One session, app not running: nothing to be unsure about.
        let world = World::new(&[A], None);
        world.mcp_call(tool, args);
        assert_eq!(world.written_to(), [A], "{tool}");
    }
}

//! What `bothwire settings` stores is used by the other commands (gh #431),
//! through the real programs. The parsing is tested in `src/bin/bothwire.rs`.
#![cfg(unix)]

mod fake_session;

use fake_session::{serve, stderr, World, A};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

const PORT: &str = "/dev/ttyFAKE0";

struct Settings(World);

impl Settings {
    fn new() -> Self {
        Self(World::new(&[A], None))
    }

    fn file(&self) -> PathBuf {
        self.0.dir.path().join("cli.json")
    }

    fn command(&self, bin: &str) -> Command {
        let mut command = self.0.command(bin);
        command
            .env("BOTHWIRE_CONFIG_DIR", self.0.dir.path())
            .stdin(Stdio::null());
        command
    }

    fn cli(&self, args: &[&str]) -> Output {
        self.command(env!("CARGO_BIN_EXE_bothwire"))
            .args(args)
            .output()
            .unwrap()
    }

    fn set(&self, key: &str, value: &str) {
        let out = self.cli(&["settings", "set", key, value]);
        assert!(out.status.success(), "{}", stderr(&out));
    }
}

/// How `args` ask a running app to open a port, given these settings.
fn asked_of_the_app(settings: &[(&str, &str)], args: &[&str]) -> Value {
    let world = Settings::new();
    for (key, value) in settings {
        world.set(key, value);
    }
    // No session has this id, so `direct` ends as soon as it has asked.
    let gone = "dddddddd-0000-4000-8000-000000000004";
    let app = serve(&world.0.socket("app"), json!({"session_id": gone}));
    world.cli(args);
    let asked = app.lock().unwrap().clone();
    asked
        .into_iter()
        .find(|c| c["cmd"] == "create_session")
        .expect("a create_session")
}

#[test]
fn each_port_setting_is_used_by_what_opens_a_port() {
    let direct = ["direct", PORT, "--background"];
    let create = ["sessions", "create", "--port", PORT];
    for args in [&direct[..], &create[..]] {
        let mut expected = asked_of_the_app(&[], args);
        assert_eq!(expected["baud"], 115200);
        for (key, value, field, sent) in [
            ("default_baud", "9600", "baud", json!(9600)),
            ("default_data_bits", "7", "data_bits", json!(7)),
            ("default_stop_bits", "2", "stop_bits", json!(2)),
            ("default_parity", "even", "parity", json!("even")),
            (
                "default_flow_control",
                "hardware",
                "flow_control",
                json!("hardware"),
            ),
        ] {
            let built_in = expected[field].take();
            expected[field] = sent;
            assert_eq!(asked_of_the_app(&[(key, value)], args), expected, "{key}");
            expected[field] = built_in;
        }
        // The command line wins, also with the built-in default.
        let given = [args, &["--baud", "115200"]].concat();
        let settings = [("default_baud", "9600")];
        assert_eq!(asked_of_the_app(&settings, &given), expected);
    }
}

#[test]
fn json_output_prints_json_unless_told_otherwise() {
    let world = Settings::new();
    let is_json = |args: &[&str]| {
        let out = world.cli(args);
        assert!(out.status.success(), "{}", stderr(&out));
        serde_json::from_slice::<Value>(&out.stdout).is_ok()
    };
    assert!(!is_json(&["status"]));
    world.set("json_output", "true");
    assert!(is_json(&["status"]));
    assert!(!is_json(&["status", "--json=false"]));
    assert!(is_json(&["sessions", "list"]));
    assert!(!is_json(&["sessions", "list", "--json=false"]));
    world.set("json_output", "false");
    assert!(!is_json(&["status"]));
    assert!(is_json(&["status", "--json"]));
}

#[test]
fn a_value_no_command_can_use_is_refused_with_what_is_accepted() {
    let world = Settings::new();
    world.set("default_baud", "9600");
    let before = std::fs::read(world.file()).unwrap();
    for (key, value, accepted) in [
        ("default_baud", "0", "from 1 to 4294967295"),
        ("default_baud", "fast", "from 1 to 4294967295"),
        ("default_data_bits", "9", "5, 6, 7 or 8"),
        ("default_stop_bits", "3", "1 or 2"),
        ("default_parity", "mark", "none, odd or even"),
        ("default_flow_control", "rts", "none, hardware or software"),
        ("json_output", "yes", "true or false"),
    ] {
        let out = world.cli(&["settings", "set", key, value]);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let said = stderr(&out);
        assert!(said.contains(key) && said.contains(accepted), "{said}");

        let out = world.cli(&["settings", "set", key, value, "--json"]);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let answer: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(answer["ok"], false);
        assert!(answer["error"].as_str().unwrap().contains(accepted));
    }
    assert_eq!(std::fs::read(world.file()).unwrap(), before);
}

/// Version 0.1.0-1 stored anything.
#[test]
fn a_bad_value_in_the_file_is_reported_and_ignored() {
    let world = Settings::new();
    let stored = r#"{"default_baud": 0, "default_parity": "mark", "json_output": true}"#;
    std::fs::write(world.file(), stored).unwrap();

    let out = world.cli(&["status"]);
    assert!(out.status.success(), "{out:?}");
    let answer: Value = serde_json::from_slice(&out.stdout).expect("json_output still counts");
    assert_eq!(answer.as_array().unwrap().len(), 1);
    let said = stderr(&out);
    assert_eq!(said.lines().count(), 2, "{said}");
    for part in [
        "default_baud",
        "default_parity",
        "none, odd or even",
        "cli.json",
    ] {
        assert!(said.contains(part), "{said}");
    }

    // `settings` says it once too, and can put it right.
    let out = world.cli(&["settings", "set", "default_baud", "9600"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(stderr(&out).lines().count(), 2, "{}", stderr(&out));
    assert_eq!(stderr(&world.cli(&["status"])), "");
}

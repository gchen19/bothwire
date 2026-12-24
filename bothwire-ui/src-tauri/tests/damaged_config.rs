//! Damaged config files and interrupted saves (gh #384), through the real
//! programs. What is recovered from a file is tested in `src/config_file.rs`
//! and `src/settings.rs`.
//!
//! Unix only: on Windows the config directory comes from the system, not from
//! an environment variable, so a test cannot move it.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

struct Home(tempfile::TempDir);

impl Home {
    fn new() -> Self {
        let home = Self(tempfile::tempdir().unwrap());
        std::fs::create_dir_all(home.config("")).unwrap();
        home
    }

    fn config(&self, name: &str) -> PathBuf {
        let parent = if cfg!(target_os = "macos") {
            "Library/Application Support"
        } else {
            ".config"
        };
        self.0.path().join(parent).join("bothwire").join(name)
    }

    fn run(&self, program: &str, args: &[&str]) -> Output {
        Command::new(program)
            .args(args)
            .env("HOME", self.0.path())
            .env("XDG_CONFIG_HOME", self.0.path().join(".config"))
            .env("BOTHWIRE_SOCKET_DIR", self.0.path())
            .env_remove("BOTHWIRE_CONFIG_DIR")
            .env_remove("BOTHWIRE_MCP_REGISTRY")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    fn cli(&self, args: &[&str]) -> Output {
        self.run(env!("CARGO_BIN_EXE_bothwire"), args)
    }

    fn baud(&self) -> serde_json::Value {
        let out = self.cli(&["settings", "show"]);
        let shown: serde_json::Value = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|e| panic!("stdout must stay JSON ({e}): {out:?}"));
        shown["default_baud"].clone()
    }

    fn copies(&self) -> usize {
        std::fs::read_dir(self.config(""))
            .unwrap()
            .filter(|e| {
                let name = e.as_ref().unwrap().file_name();
                name.to_string_lossy().contains(".damaged-")
            })
            .count()
    }
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn a_save_that_is_killed_leaves_the_old_settings() {
    let home = Home::new();
    let set = ["settings", "set", "default_baud", "57600"];
    assert!(home.cli(&set).status.success());

    // No file may grow past 0 bytes: the system kills the program at its first
    // write to one.
    let script = "ulimit -c 0; ulimit -f 0; exec \"$0\" settings set default_baud 9600";
    let killed = home.run("/bin/sh", &["-c", script, env!("CARGO_BIN_EXE_bothwire")]);
    assert!(!killed.status.success(), "{killed:?}");

    assert_eq!(home.baud(), 57600);
}

#[test]
fn a_save_that_fails_halfway_leaves_only_the_old_settings() {
    let home = Home::new();
    let set = ["settings", "set", "default_baud", "57600"];
    assert!(home.cli(&set).status.success());

    // As above, but a write is an error, as on a full disk.
    let script = "trap '' XFSZ; ulimit -f 0; exec \"$0\" settings set default_baud 9600";
    let failed = home.run("/bin/sh", &["-c", script, env!("CARGO_BIN_EXE_bothwire")]);
    assert_eq!(failed.status.code(), Some(1), "{failed:?}");

    assert_eq!(home.baud(), 57600);
    let files = std::fs::read_dir(home.config("")).unwrap();
    let files: Vec<_> = files.map(|e| e.unwrap().file_name()).collect();
    assert_eq!(files, ["cli.json"]);
}

#[test]
fn the_cli_keeps_the_good_fields_and_says_so_on_stderr() {
    let home = Home::new();
    let damaged = r#"{"default_baud": 57600, "default_data_bits": "eight"}"#;
    std::fs::write(home.config("cli.json"), damaged).unwrap();
    assert_eq!(home.baud(), 57600);

    let set = ["settings", "set", "default_parity", "even", "--json"];
    let out = home.cli(&set);
    let said = stderr(&out);
    assert!(said.contains("cli.json") && said.contains("default_data_bits"));
    assert!(said.contains(".damaged-"), "{said}");
    let reply: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(reply["ok"], true);

    // The save repaired the file, and one copy is enough for all these starts.
    assert_eq!(stderr(&home.cli(&["settings", "show"])), "");
    assert_eq!(home.baud(), 57600);
    assert_eq!(home.copies(), 1);
}

#[test]
fn the_mcp_server_says_so_on_stderr_only() {
    let home = Home::new();
    std::fs::write(home.config("mcp-sessions.json"), "[{").unwrap();
    let out = home.run(env!("CARGO_BIN_EXE_bothwire-mcp"), &[]);
    assert!(stderr(&out).contains("mcp-sessions.json"), "{out:?}");
    assert_eq!(out.stdout, b"", "stdout is MCP's");
    assert_eq!(home.copies(), 1);
}

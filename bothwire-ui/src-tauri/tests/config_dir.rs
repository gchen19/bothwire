//! `BOTHWIRE_CONFIG_DIR` (gh #422), through the real CLI and MCP server. The
//! app's half is tested in `src/lib.rs`, because the app needs a screen.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const CLI: &str = env!("CARGO_BIN_EXE_bothwire");
const MCP: &str = env!("CARGO_BIN_EXE_bothwire-mcp");

/// A home with nothing in it, which is also the folder programs start in.
struct Home(tempfile::TempDir);

impl Home {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn at(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    fn run(&self, program: &str, args: &[&str], env: &[(&str, &Path)]) -> Output {
        Command::new(program)
            .args(args)
            .current_dir(self.0.path())
            .env("HOME", self.0.path())
            .env("XDG_CONFIG_HOME", self.at(".config"))
            .env_remove("BOTHWIRE_CONFIG_DIR")
            .env_remove("BOTHWIRE_MCP_REGISTRY")
            .env_remove("BOTHWIRE_SETTINGS_FILE")
            .envs(env.iter().copied())
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    /// Save a CLI default, and say which file the CLI calls its own.
    fn save_a_default(&self, env: &[(&str, &Path)]) -> PathBuf {
        let out = self.run(CLI, &["settings", "set", "default_baud", "57600"], env);
        assert!(out.status.success(), "{out:?}");
        let out = self.run(CLI, &["settings", "path"], env);
        PathBuf::from(String::from_utf8(out.stdout).unwrap().trim_end())
    }

    fn names(&self) -> Vec<String> {
        names(self.0.path())
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn the_cli_keeps_its_file_there_and_makes_no_other() {
    let home = Home::new();
    let dir = home.at("dev");
    let env = [("BOTHWIRE_CONFIG_DIR", dir.as_path())];
    assert_eq!(home.save_a_default(&env), dir.join("cli.json"));
    assert_eq!(names(&dir), ["cli.json"]);
    assert_eq!(home.names(), ["dev"]);

    let out = home.run(CLI, &["settings", "show"], &env);
    let shown: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(shown["default_baud"], 57600);
}

#[test]
fn a_relative_path_starts_where_the_program_was_started() {
    let home = Home::new();
    let shown = home.save_a_default(&[("BOTHWIRE_CONFIG_DIR", Path::new("dev"))]);
    assert_eq!(names(&home.at("dev")), ["cli.json"]);
    assert!(shown.is_absolute(), "{shown:?}");
}

/// Starts the MCP server with a damaged list of sessions, which it reports and
/// copies: that shows where it reads and where it writes.
#[test]
fn the_mcp_server_keeps_its_registry_there_unless_that_has_its_own_path() {
    let home = Home::new();
    let (dir, own) = (home.at("dev"), home.at("own"));
    for dir in [&dir, &own] {
        std::fs::create_dir(dir).unwrap();
        std::fs::write(dir.join("mcp-sessions.json"), "[{").unwrap();
    }
    let registry = own.join("mcp-sessions.json");
    let only_dir = [("BOTHWIRE_CONFIG_DIR", dir.as_path())];
    let both = [only_dir[0], ("BOTHWIRE_MCP_REGISTRY", registry.as_path())];

    for (env, read, left_alone) in [(&both[..], &own, Some(&dir)), (&only_dir[..], &dir, None)] {
        let out = home.run(MCP, &[], env);
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        let file = read.join("mcp-sessions.json");
        assert!(said.contains(&file.display().to_string()), "{said}");
        assert_eq!(names(read).len(), 2, "the file and its copy: {read:?}");
        if let Some(other) = left_alone {
            assert_eq!(names(other), ["mcp-sessions.json"]);
        }
    }
    assert_eq!(home.names(), ["dev", "own"]);
}

/// Unix only: elsewhere this would write to the real config directory.
#[cfg(unix)]
#[test]
fn an_empty_value_is_no_value() {
    let home = Home::new();
    let empty = Path::new("");
    let shown = home.save_a_default(&[("BOTHWIRE_CONFIG_DIR", empty)]);
    assert!(shown.ends_with("bothwire/cli.json"), "{shown:?}");
    assert!(shown.starts_with(home.0.path()), "{shown:?}");
    assert!(shown.exists());
}

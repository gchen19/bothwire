//! `binate-mcp --version` and `--help` (gh #367). Both used to start the server
//! and wait for a client, so the release checklist's version check hung.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Run with stdin held open, as in a terminal: that is what used to hang.
fn run(flag: &str) -> (bool, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_binate-mcp"))
        .arg(flag)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start binate-mcp");
    let _stdin = child.stdin.take();
    let deadline = Instant::now() + Duration::from_secs(20);
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait for binate-mcp") {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("binate-mcp {flag} is still running after 20 s");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut out = String::new();
    child
        .stdout
        .take()
        .expect("stdout")
        .read_to_string(&mut out)
        .expect("read stdout");
    (status.success(), out)
}

#[test]
fn version_prints_the_version_and_exits() {
    let expected = format!("binate-mcp {}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!(run("--version"), (true, expected.clone()));
    assert_eq!(run("-V"), (true, expected));
}

#[test]
fn help_says_what_it_is_and_exits() {
    let (ok, out) = run("--help");
    assert!(ok);
    assert!(out.contains("Usage: binate-mcp"), "{out}");
    assert!(out.contains("BINATE_MCP_TOOLS"), "{out}");
}

//! Who touched this session, and what they did (gh #221).
//!
//! The app could already show *how many* clients were attached (gh #182) and
//! nothing else: not who, not what they did, not what happened five minutes
//! ago. A user walking up to a session that just had 400 bytes written to it
//! had no way to find out that it was `bothwire-mcp` at 12:03.
//!
//! Two pieces live here:
//!
//! * a **roster** of attached clients — each connection may introduce itself
//!   with `client_hello`; those that don't stay anonymous rather than being
//!   rejected, because third-party scripts must keep working, and
//! * a bounded **activity ring**, one per session, recording attach/detach,
//!   every command that changes something, and how each file transfer ended.
//!
//! Reads are deliberately absent from the log. `session_info`, `hex_dump` and
//! `ping` happen constantly (a discovery sweep every 5 s); recording them would
//! bury the writes that actually matter.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// How many entries a session keeps. Sized for "what just happened" — a few
/// minutes of a chatty script — not for archival.
pub const ACTIVITY_CAPACITY: usize = 500;

/// A client attached to a session's socket.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ClientInfo {
    /// Connection id, unique within this session's lifetime.
    pub id: u64,
    /// What the client called itself in `client_hello`, if anything.
    pub name: Option<String>,
    /// Self-declared kind: `cli`, `mcp`, `script`, `gui`, … Free-form on
    /// purpose; the set of things that can drive a session will keep growing.
    pub kind: Option<String>,
    pub pid: Option<u32>,
}

impl ClientInfo {
    fn anonymous(id: u64) -> Self {
        Self {
            id,
            name: None,
            kind: None,
            pid: None,
        }
    }

    /// One-line attribution for a log entry: `bothwire-mcp (pid 8421)`, or
    /// `client 3` for a client that never introduced itself.
    pub fn label(&self) -> String {
        match (&self.name, self.pid) {
            (Some(name), Some(pid)) => format!("{} (pid {})", name, pid),
            (Some(name), None) => name.clone(),
            (None, Some(pid)) => format!("client {} (pid {})", self.id, pid),
            (None, None) => format!("client {}", self.id),
        }
    }
}

/// One recorded thing that happened to a session.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ActivityEntry {
    /// Milliseconds since the Unix epoch — the frontend formats it.
    pub timestamp: u64,
    /// `attach`, `detach`, `transfer`, or the socket command name (`send`,
    /// `shutdown`, …).
    pub action: String,
    /// Who did it, already rendered (see [`ClientInfo::label`]).
    pub client: String,
    /// Short human-readable specifics: `14 B`, `decoder: nmea`, an error.
    pub detail: Option<String>,
    /// False when the session refused the command.
    pub ok: bool,
}

/// Per-session roster + ring buffer.
#[derive(Debug, Default)]
pub struct ActivityLog {
    next_client_id: AtomicU64,
    clients: Mutex<HashMap<u64, ClientInfo>>,
    entries: Mutex<Vec<ActivityEntry>>,
}

impl ActivityLog {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a newly-counted client and return its connection id.
    pub fn attach(&self, now_ms: u64) -> u64 {
        let id = self.next_client_id.fetch_add(1, Ordering::SeqCst) + 1;
        let info = ClientInfo::anonymous(id);
        let label = info.label();
        self.clients.lock().unwrap().insert(id, info);
        self.record(now_ms, "attach", &label, None, true);
        id
    }

    /// Apply a `client_hello`. Unknown ids are ignored — a probe never
    /// registered, and shouldn't be able to conjure a roster entry.
    pub fn introduce(
        &self,
        id: u64,
        name: Option<String>,
        kind: Option<String>,
        pid: Option<u32>,
        now_ms: u64,
    ) -> Option<ClientInfo> {
        let mut clients = self.clients.lock().unwrap();
        let entry = clients.get_mut(&id)?;
        entry.name = name;
        entry.kind = kind;
        entry.pid = pid;
        let info = entry.clone();
        drop(clients);
        self.record(now_ms, "hello", &info.label(), info.kind.clone(), true);
        Some(info)
    }

    pub fn detach(&self, id: u64, now_ms: u64) {
        let removed = self.clients.lock().unwrap().remove(&id);
        if let Some(info) = removed {
            self.record(now_ms, "detach", &info.label(), None, true);
        }
    }

    /// Record a command. `id` is the acting connection; an unknown id is
    /// attributed anonymously rather than dropped.
    pub fn record_command(
        &self,
        id: u64,
        now_ms: u64,
        action: &str,
        detail: Option<String>,
        ok: bool,
    ) {
        let label = self
            .clients
            .lock()
            .unwrap()
            .get(&id)
            .map(|c| c.label())
            .unwrap_or_else(|| format!("client {}", id));
        self.record(now_ms, action, &label, detail, ok);
    }

    /// Record something the user did in the app, which is not a client.
    pub fn record_app(&self, now_ms: u64, action: &str, detail: Option<String>, ok: bool) {
        self.record(now_ms, action, "Bothwire app", detail, ok);
    }

    fn record(&self, now_ms: u64, action: &str, client: &str, detail: Option<String>, ok: bool) {
        let mut entries = self.entries.lock().unwrap();
        if entries.len() >= ACTIVITY_CAPACITY {
            let overflow = entries.len() - ACTIVITY_CAPACITY + 1;
            entries.drain(0..overflow);
        }
        entries.push(ActivityEntry {
            timestamp: now_ms,
            action: action.to_string(),
            client: client.to_string(),
            detail,
            ok,
        });
    }

    /// Everyone attached right now, oldest connection first.
    pub fn clients(&self) -> Vec<ClientInfo> {
        let mut list: Vec<ClientInfo> = self.clients.lock().unwrap().values().cloned().collect();
        list.sort_by_key(|c| c.id);
        list
    }

    pub fn client_count(&self) -> usize {
        self.clients.lock().unwrap().len()
    }

    /// The most recent `limit` entries, oldest first.
    pub fn entries(&self, limit: usize) -> Vec<ActivityEntry> {
        let entries = self.entries.lock().unwrap();
        let start = entries.len().saturating_sub(limit);
        entries[start..].to_vec()
    }
}

/// Wall-clock milliseconds. Passed into [`ActivityLog`] rather than read inside
/// it so tests can pin time.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Commands worth recording, and how to describe them.
///
/// Everything here changes something — the device, the session's configuration,
/// or state another client is reading. Reads are excluded so a discovery sweep
/// or a status poll can't drown the log.
pub fn describe_command(cmd: &str, parsed: &serde_json::Value) -> Option<Option<String>> {
    let text_len = || {
        parsed
            .get("data")
            .and_then(|v| v.as_str())
            .map(|d| format!("{} B", d.len()))
    };
    match cmd {
        "send" => Some(text_len()),
        "send_hex" => Some(
            parsed
                .get("data")
                .and_then(|v| v.as_str())
                .map(|d| format!("{} bytes hex", d.split_whitespace().count())),
        ),
        "send_break" => Some(None),
        "set_dtr" | "set_rts" => Some(parsed.get("enabled").and_then(|v| v.as_bool()).map(|on| {
            if on {
                "on".into()
            } else {
                "off".into()
            }
        })),
        "config_update" => Some(
            parsed
                .get("baud_rate")
                .and_then(|v| v.as_u64())
                .map(|b| format!("{} baud", b)),
        ),
        "decoder_enable" | "decoder_disable" => Some(
            parsed
                .get("id")
                .and_then(|v| v.as_str())
                .map(|id| id.to_string()),
        ),
        "hex_clear" => Some(None),
        "log_start" => Some(
            parsed
                .get("path")
                .and_then(|v| v.as_str())
                .map(|p| p.to_string()),
        ),
        "log_stop" => Some(None),
        "shutdown" => Some(None),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_anonymous_clients_are_labelled_by_connection() {
        let log = ActivityLog::new();
        let id = log.attach(1_000);
        assert_eq!(log.clients()[0].label(), format!("client {}", id));
    }

    /// The whole point of `client_hello`: "1 client" becomes "bothwire-mcp".
    #[test]
    fn test_hello_names_the_client() {
        let log = ActivityLog::new();
        let id = log.attach(1_000);
        let info = log
            .introduce(
                id,
                Some("bothwire-mcp".into()),
                Some("mcp".into()),
                Some(8421),
                1_001,
            )
            .expect("known client");
        assert_eq!(info.label(), "bothwire-mcp (pid 8421)");
        assert_eq!(log.clients()[0].kind.as_deref(), Some("mcp"));
    }

    /// A client that never says hello must keep working — third-party scripts
    /// predate this protocol and will never send it.
    #[test]
    fn test_hello_is_optional() {
        let log = ActivityLog::new();
        let id = log.attach(1_000);
        log.record_command(id, 1_002, "send", Some("4 B".into()), true);
        let entries = log.entries(10);
        assert_eq!(entries.last().unwrap().client, format!("client {}", id));
    }

    #[test]
    fn test_hello_from_an_unknown_connection_is_ignored() {
        let log = ActivityLog::new();
        assert!(log
            .introduce(99, Some("ghost".into()), None, None, 1)
            .is_none());
        assert!(log.clients().is_empty());
    }

    #[test]
    fn test_attach_and_detach_are_recorded_and_rostered() {
        let log = ActivityLog::new();
        let id = log.attach(10);
        assert_eq!(log.client_count(), 1);
        log.detach(id, 20);
        assert_eq!(log.client_count(), 0);

        let entries = log.entries(10);
        let actions: Vec<&str> = entries.iter().map(|e| e.action.as_str()).collect();
        assert_eq!(actions, vec!["attach", "detach"]);
    }

    #[test]
    fn test_failures_are_recorded_as_failures() {
        let log = ActivityLog::new();
        let id = log.attach(1);
        log.record_command(id, 2, "send", Some("No serial connection".into()), false);
        let last = log.entries(1).pop().unwrap();
        assert!(!last.ok);
        assert_eq!(last.detail.as_deref(), Some("No serial connection"));
    }

    /// Bounded: a long-running session must not grow a log forever.
    #[test]
    fn test_ring_buffer_drops_the_oldest() {
        let log = ActivityLog::new();
        let id = log.attach(0);
        for i in 0..ACTIVITY_CAPACITY + 50 {
            log.record_command(id, i as u64, "send", None, true);
        }
        let entries = log.entries(ACTIVITY_CAPACITY * 2);
        assert_eq!(entries.len(), ACTIVITY_CAPACITY);
        // The attach entry is long gone; the oldest survivor is a `send`.
        assert_eq!(entries[0].action, "send");
    }

    #[test]
    fn test_entries_returns_the_most_recent() {
        let log = ActivityLog::new();
        let id = log.attach(0);
        for i in 0..10 {
            log.record_command(id, i, "send", Some(format!("{}", i)), true);
        }
        let last_three = log.entries(3);
        assert_eq!(last_three.len(), 3);
        assert_eq!(last_three[2].detail.as_deref(), Some("9"));
    }

    /// Reads are excluded on purpose: a discovery sweep every 5 s would
    /// otherwise bury the writes that matter.
    #[test]
    fn test_read_only_commands_are_not_logged() {
        for cmd in [
            "ping",
            "session_info",
            "hex_dump",
            "decoder_list",
            "config_get",
            "modem_status",
            "get_buffer",
            "wait_for",
            "subscribe",
        ] {
            assert!(
                describe_command(cmd, &serde_json::json!({})).is_none(),
                "{cmd} should not be logged"
            );
        }
    }

    #[test]
    fn test_write_commands_describe_themselves() {
        let d = |cmd: &str, v: serde_json::Value| describe_command(cmd, &v).unwrap();
        // "AT\r" is three bytes: the escape is a real carriage return.
        assert_eq!(
            d("send", serde_json::json!({"data": "AT\r"})),
            Some("3 B".into())
        );
        assert_eq!(
            d("send_hex", serde_json::json!({"data": "41 54 0D"})),
            Some("3 bytes hex".into())
        );
        assert_eq!(
            d("set_dtr", serde_json::json!({"enabled": true})),
            Some("on".into())
        );
        assert_eq!(
            d("decoder_enable", serde_json::json!({"id": "nmea"})),
            Some("nmea".into())
        );
        assert_eq!(
            d("config_update", serde_json::json!({"baud_rate": 9600})),
            Some("9600 baud".into())
        );
        assert_eq!(d("send_break", serde_json::json!({})), None);
        assert_eq!(d("shutdown", serde_json::json!({})), None);
    }
}

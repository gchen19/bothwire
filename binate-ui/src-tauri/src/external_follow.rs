//! Streaming an external session's traffic into the app (gh #226).
//!
//! [`discovery`](crate::discovery) answers *what exists* with one `ping` per
//! sweep. This answers *what it's saying*: hold a connection open to a session
//! another process owns, `subscribe` to its `hex` and `rx` channels, and
//! forward every event to the frontend.
//!
//! Unlike a probe, a subscriber **is** a driving client — the far side counts
//! us and lights its own gh #182 indicator while we watch. That is honest, and
//! it's why attaching is scoped to "an external session is selected": the app
//! must not sit attached to every session it has ever discovered.
//!
//! One socket per session id, reference-counted: two windows can show the same
//! external session, and the first to look away must not cut the other one off.
//! Asking twice is therefore a no-op rather than an error, and a re-render or a
//! double-click can't stack two subscriptions on one session.

use crate::ipc::{self, LocalStream, LocalWriter};
use serde::Serialize;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

/// How long [`FollowRegistry::stop`] waits for the reader thread to notice and
/// exit before detaching it.
///
/// A blocking `join` is not safe here. Unblocking the reader depends on the far
/// side closing or answering, and on Windows closing our writer half does *not*
/// interrupt a peer's pending read on the same pipe — so a session that stops
/// answering wedges whoever called `stop`. On Windows CI that was the test
/// harness: two tests hung until the job's 45-minute timeout. The thread exits
/// on its own when the pipe finally closes; we just stop waiting for it.
const STOP_GRACE: Duration = Duration::from_millis(500);

/// Callback the app uses to push a forwarded event to the frontend.
/// `(session_id, event_name, payload)`.
pub type EventSink = dyn Fn(&str, &str, serde_json::Value) + Send + Sync;

/// A live attachment to one external session.
struct Follow {
    /// How many views asked for this stream. Two windows can show the same
    /// external session; the first `stop` must not cut the other one off.
    refs: usize,
    running: Arc<AtomicBool>,
    /// Held so `stop` can unsubscribe politely before dropping the socket —
    /// the far side tears subscriptions down on disconnect anyway, but saying
    /// so releases its observers immediately rather than on its next read.
    writer: Arc<Mutex<Option<LocalWriter>>>,
    /// Signalled by the reader thread as it exits; waited on with a deadline
    /// rather than joined (see [`STOP_GRACE`]).
    finished: mpsc::Receiver<()>,
}

/// Every session this process is currently streaming from.
#[derive(Default)]
pub struct FollowRegistry {
    follows: Mutex<HashMap<String, Follow>>,
}

/// What `external_follow_start` reports back.
#[derive(Debug, Serialize, PartialEq)]
pub struct FollowStarted {
    pub session_id: String,
    /// False when a follow was already running — the call is idempotent.
    pub started: bool,
}

impl FollowRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// True if this process is currently streaming `session_id`.
    pub fn is_following(&self, session_id: &str) -> bool {
        self.follows.lock().unwrap().contains_key(session_id)
    }

    pub fn active(&self) -> Vec<String> {
        self.follows.lock().unwrap().keys().cloned().collect()
    }

    /// Attach to `session_id` and forward its `hex` + `rx` events through
    /// `sink` until [`stop`](Self::stop) — or until the far side goes away, at
    /// which point the follow removes itself.
    pub fn start(
        &self,
        session_id: &str,
        sink: Arc<EventSink>,
        registry: Arc<FollowRegistry>,
    ) -> Result<FollowStarted, String> {
        {
            let mut follows = self.follows.lock().unwrap();
            if let Some(existing) = follows.get_mut(session_id) {
                existing.refs += 1;
                return Ok(FollowStarted {
                    session_id: session_id.to_string(),
                    started: false,
                });
            }
        }

        let socket_path = ipc::session_socket_path(session_id);
        let stream = LocalStream::connect(&socket_path).map_err(|e| {
            if ipc::error_means_not_running(e.kind()) {
                format!("Session {} is no longer listening", session_id)
            } else {
                format!("Connect {}: {}", socket_path, e)
            }
        })?;
        let (reader_half, mut writer_half) = stream
            .into_split()
            .map_err(|e| format!("Split {}: {}", socket_path, e))?;

        writer_half
            .write_all(b"{\"cmd\":\"subscribe\",\"channels\":[\"hex\",\"rx\"]}\n")
            .map_err(|e| format!("Subscribe {}: {}", socket_path, e))?;
        writer_half
            .flush()
            .map_err(|e| format!("Subscribe {}: {}", socket_path, e))?;

        let running = Arc::new(AtomicBool::new(true));
        let writer = Arc::new(Mutex::new(Some(writer_half)));

        let (finished_tx, finished) = mpsc::channel();
        let thread_running = running.clone();
        let thread_id = session_id.to_string();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(reader_half);
            let mut line = String::new();
            while thread_running.load(Ordering::Relaxed) {
                line.clear();
                match reader.read_line(&mut line) {
                    // EOF: the owner closed the session or exited.
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let Ok(value) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
                    continue;
                };
                // Responses (`{"ok":…}`) are the subscribe/unsubscribe acks;
                // only pushed events carry `event`.
                let Some(event) = value.get("event").and_then(|v| v.as_str()) else {
                    continue;
                };
                let payload = value
                    .get("data")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                match event {
                    "hex" => sink(&thread_id, "external-hex", payload),
                    "rx" => sink(&thread_id, "external-rx", payload),
                    _ => {}
                }
            }
            // Distinguish "the far side went away" from "we let go". `stop`
            // clears the flag *before* closing our half, so a false here means
            // this exit was deliberate — reporting it as an ended stream would
            // make every detach (a re-render, a window close) look to the user
            // like the session had died.
            let far_side_lost = thread_running.swap(false, Ordering::Relaxed);
            if far_side_lost {
                // Drop our entry so the next `start` reconnects rather than
                // finding a dead one.
                registry.forget(&thread_id);
                sink(&thread_id, "external-follow-ended", serde_json::Value::Null);
            }
            // Let `stop` know we're gone; an error just means nobody waited.
            let _ = finished_tx.send(());
        });

        self.follows.lock().unwrap().insert(
            session_id.to_string(),
            Follow {
                refs: 1,
                running,
                writer,
                finished,
            },
        );

        Ok(FollowStarted {
            session_id: session_id.to_string(),
            started: true,
        })
    }

    /// Release one interest in `session_id`'s stream.
    ///
    /// The subscription is torn down when the last interested view lets go.
    /// Returns false if nothing was following.
    pub fn stop(&self, session_id: &str) -> bool {
        let removed = {
            let mut follows = self.follows.lock().unwrap();
            match follows.get_mut(session_id) {
                Some(follow) if follow.refs > 1 => {
                    follow.refs -= 1;
                    return true;
                }
                Some(_) => follows.remove(session_id),
                None => None,
            }
        };
        let Some(follow) = removed else {
            return false;
        };
        follow.running.store(false, Ordering::Relaxed);
        if let Some(mut writer) = follow.writer.lock().unwrap().take() {
            let _ = writer.write_all(b"{\"cmd\":\"unsubscribe\"}\n");
            let _ = writer.flush();
            // On Unix this closes both directions and unblocks the reader's
            // `read_line`; on Windows a peer's pending read is unaffected,
            // which is why the wait below is bounded rather than a `join`.
            let _ = writer.shutdown();
        }
        let _ = follow.finished.recv_timeout(STOP_GRACE);
        true
    }

    /// Drop the bookkeeping for a follow whose reader thread has already
    /// exited. Deliberately does not join — it is called *from* that thread.
    fn forget(&self, session_id: &str) {
        self.follows.lock().unwrap().remove(session_id);
    }

    /// Detach from everything (window closing, app shutting down).
    pub fn stop_all(&self) {
        let ids: Vec<String> = self.active();
        for id in ids {
            self.stop(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;
    use std::time::Duration;

    static SEQ: AtomicU32 = AtomicU32::new(0);

    /// Non-UUID fixture names, so a real app or MCP running alongside the test
    /// never mistakes one for a session.
    fn fixture_id(label: &str) -> String {
        format!(
            "test-follow-{}-{}-{}",
            label,
            std::process::id(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        )
    }

    /// A stand-in session server: acks `subscribe`, then pushes `lines`.
    fn spawn_session(id: &str, lines: Vec<String>) -> String {
        let socket = ipc::session_socket_path(id);
        let listener = ipc::LocalListener::bind(&socket).expect("bind fixture socket");
        std::thread::spawn(move || {
            while let Ok(stream) = listener.accept() {
                let Ok((reader, mut writer)) = stream.into_split() else {
                    continue;
                };
                let lines = lines.clone();
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(reader);
                    let mut first = String::new();
                    if reader.read_line(&mut first).is_err() {
                        return;
                    }
                    let _ = writer.write_all(b"{\"ok\":true,\"subscribed\":[\"hex\",\"rx\"]}\n");
                    let _ = writer.flush();
                    for line in lines {
                        if writer.write_all(line.as_bytes()).is_err() {
                            return;
                        }
                        let _ = writer.write_all(b"\n");
                        let _ = writer.flush();
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    // Keep answering, like the real server: the client sends
                    // `unsubscribe` on detach and a server that never replies
                    // is exactly the wedge `STOP_GRACE` exists to survive.
                    loop {
                        let mut rest = String::new();
                        match reader.read_line(&mut rest) {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {}
                        }
                        if writer.write_all(b"{\"ok\":true}\n").is_err() {
                            break;
                        }
                        let _ = writer.flush();
                    }
                });
            }
        });
        std::thread::sleep(Duration::from_millis(50));
        socket
    }

    type Captured = Arc<Mutex<Vec<(String, String, serde_json::Value)>>>;

    fn capturing_sink() -> (Arc<EventSink>, Captured) {
        let seen: Captured = Arc::new(Mutex::new(Vec::new()));
        let seen_cb = seen.clone();
        let sink: Arc<EventSink> = Arc::new(move |id: &str, event: &str, payload| {
            seen_cb
                .lock()
                .unwrap()
                .push((id.to_string(), event.to_string(), payload));
        });
        (sink, seen)
    }

    fn wait_for(seen: &Captured, count: usize) {
        for _ in 0..100 {
            if seen.lock().unwrap().len() >= count {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn test_forwards_rx_and_hex_events() {
        let id = fixture_id("events");
        let socket = spawn_session(
            &id,
            vec![
                r#"{"event":"rx","data":{"bytes":"4F4B","text":"OK","length":2}}"#.into(),
                r#"{"event":"hex","data":{"direction":"RX","hex":"4F 4B","ascii":"OK"}}"#.into(),
            ],
        );

        let registry = Arc::new(FollowRegistry::new());
        let (sink, seen) = capturing_sink();
        let started = registry
            .start(&id, sink, registry.clone())
            .expect("follow starts");
        assert!(started.started);

        wait_for(&seen, 2);
        let events = seen.lock().unwrap().clone();
        let names: Vec<&str> = events.iter().map(|(_, e, _)| e.as_str()).collect();
        assert!(names.contains(&"external-rx"), "{names:?}");
        assert!(names.contains(&"external-hex"), "{names:?}");
        let rx = events.iter().find(|(_, e, _)| e == "external-rx").unwrap();
        assert_eq!(rx.0, id);
        assert_eq!(rx.2["text"], "OK");

        registry.stop(&id);
        let _ = std::fs::remove_file(&socket);
    }

    /// Acks and other responses aren't events — forwarding them would push
    /// `{"ok":true}` into the UI as if the device had said it.
    #[test]
    fn test_ignores_command_responses() {
        let id = fixture_id("acks");
        let socket = spawn_session(
            &id,
            vec![
                r#"{"ok":true}"#.into(),
                r#"{"event":"rx","data":{"text":"hi"}}"#.into(),
            ],
        );

        let registry = Arc::new(FollowRegistry::new());
        let (sink, seen) = capturing_sink();
        registry.start(&id, sink, registry.clone()).unwrap();
        wait_for(&seen, 1);

        let events = seen.lock().unwrap().clone();
        assert_eq!(events.len(), 1, "only the rx event should be forwarded");
        assert_eq!(events[0].1, "external-rx");

        registry.stop(&id);
        let _ = std::fs::remove_file(&socket);
    }

    /// Following twice must not stack two subscriptions on one session.
    #[test]
    fn test_start_is_idempotent() {
        let id = fixture_id("twice");
        let socket = spawn_session(&id, vec![]);

        let registry = Arc::new(FollowRegistry::new());
        let (sink, _seen) = capturing_sink();
        assert!(
            registry
                .start(&id, sink.clone(), registry.clone())
                .unwrap()
                .started
        );
        let again = registry.start(&id, sink, registry.clone()).unwrap();
        assert!(!again.started, "second start should be a no-op");
        assert_eq!(registry.active().len(), 1);

        registry.stop(&id);
        let _ = std::fs::remove_file(&socket);
    }

    /// React remounts an effect (StrictMode, a re-render, switching away and
    /// back), so start/stop pairs are routine. A *deliberate* detach must not
    /// look like the session dying — that made the pane announce "the session
    /// went away" while it was sitting there working.
    #[test]
    fn test_deliberate_stop_does_not_report_the_session_as_ended() {
        let id = fixture_id("quiet-stop");
        let socket = spawn_session(&id, vec![]);

        let registry = Arc::new(FollowRegistry::new());
        let (sink, seen) = capturing_sink();
        registry.start(&id, sink, registry.clone()).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        registry.stop(&id);
        std::thread::sleep(Duration::from_millis(100));

        let events = seen.lock().unwrap().clone();
        assert!(
            !events.iter().any(|(_, e, _)| e == "external-follow-ended"),
            "detaching is not the session ending: {events:?}"
        );

        let _ = std::fs::remove_file(&socket);
    }

    /// Two views on one session: the first to let go must leave the stream up.
    #[test]
    fn test_follow_is_reference_counted() {
        let id = fixture_id("refcount");
        let socket = spawn_session(&id, vec![]);

        let registry = Arc::new(FollowRegistry::new());
        let (sink, _seen) = capturing_sink();
        assert!(
            registry
                .start(&id, sink.clone(), registry.clone())
                .unwrap()
                .started
        );
        assert!(!registry.start(&id, sink, registry.clone()).unwrap().started);

        assert!(registry.stop(&id), "first release");
        assert!(
            registry.is_following(&id),
            "still watched by the second view"
        );

        assert!(registry.stop(&id), "last release");
        assert!(
            !registry.is_following(&id),
            "torn down once nobody is watching"
        );

        let _ = std::fs::remove_file(&socket);
    }

    #[test]
    fn test_stop_detaches_and_reports_whether_it_did() {
        let id = fixture_id("stop");
        let socket = spawn_session(&id, vec![]);

        let registry = Arc::new(FollowRegistry::new());
        let (sink, _seen) = capturing_sink();
        registry.start(&id, sink, registry.clone()).unwrap();
        assert!(registry.is_following(&id));

        assert!(registry.stop(&id), "stop reports it detached");
        assert!(!registry.is_following(&id));
        assert!(!registry.stop(&id), "second stop is a no-op");

        let _ = std::fs::remove_file(&socket);
    }

    /// The owner exiting has to end the follow on its own — otherwise the app
    /// keeps a dead entry and never reattaches when the session comes back.
    #[test]
    fn test_follow_ends_when_the_session_goes_away() {
        let id = fixture_id("gone");
        let socket = ipc::session_socket_path(&id);
        let listener = ipc::LocalListener::bind(&socket).expect("bind");
        std::thread::spawn(move || {
            if let Ok(stream) = listener.accept() {
                // Stay up long enough for `start` to finish subscribing, then
                // vanish. Hanging up *immediately* raced the subscribe write
                // and failed the attach instead of the read — which is the
                // opposite of what this test is about.
                std::thread::sleep(Duration::from_millis(150));
                drop(stream);
            }
        });
        std::thread::sleep(Duration::from_millis(50));

        let registry = Arc::new(FollowRegistry::new());
        let (sink, seen) = capturing_sink();
        registry.start(&id, sink, registry.clone()).unwrap();

        for _ in 0..100 {
            if !registry.is_following(&id) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!registry.is_following(&id), "follow should clean itself up");
        let events = seen.lock().unwrap().clone();
        assert!(
            events.iter().any(|(_, e, _)| e == "external-follow-ended"),
            "the frontend must be told the stream ended: {events:?}"
        );

        let _ = std::fs::remove_file(&socket);
    }

    #[test]
    fn test_start_on_a_dead_socket_is_an_actionable_error() {
        let id = fixture_id("dead");
        let err = FollowRegistry::new()
            .start(&id, capturing_sink().0, Arc::new(FollowRegistry::new()))
            .unwrap_err();
        assert!(err.contains("no longer listening"), "{err}");
    }

    #[test]
    fn test_stop_all_detaches_everything() {
        let a = fixture_id("all-a");
        let b = fixture_id("all-b");
        let sa = spawn_session(&a, vec![]);
        let sb = spawn_session(&b, vec![]);

        let registry = Arc::new(FollowRegistry::new());
        let (sink, _seen) = capturing_sink();
        registry.start(&a, sink.clone(), registry.clone()).unwrap();
        registry.start(&b, sink, registry.clone()).unwrap();
        assert_eq!(registry.active().len(), 2);

        registry.stop_all();
        assert!(registry.active().is_empty());

        let _ = std::fs::remove_file(&sa);
        let _ = std::fs::remove_file(&sb);
    }
}

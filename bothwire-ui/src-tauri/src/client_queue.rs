//! What a session has to say to one client of its socket (gh #456).
//!
//! Most events are made by the thread that reads the port, which must never wait
//! for a client: one that is suspended, or sits in a pager, would stop the session.
//! So each client has one queue, with a thread that writes it to the socket. When
//! too much is waiting, events are left out, and the client is told how many at the
//! place where they are missing. Answers to its commands are never left out.

use crate::ipc::LocalWriter;
use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::{Arc, Condvar, Mutex, Weak};

/// How much may wait for one client. A device at 3 Mbaud makes some 30,000 events
/// a second on all channels, so a client can fall seconds behind and miss nothing.
const MAX_EVENTS: usize = 100_000;
const MAX_EVENT_BYTES: usize = 16 * 1024 * 1024;

/// How much is written at once.
const BATCH_BYTES: usize = 64 * 1024;

enum Entry {
    Event(String),
    Answer(String),
    /// This many events are missing here.
    Dropped(u64),
}

#[derive(Default)]
struct State {
    entries: VecDeque<Entry>,
    events: usize,
    event_bytes: usize,
    /// Set when an event does not fit. Events are then left out until half of the
    /// queue is free, so that a slow client gets a few long gaps, not many short ones.
    full: bool,
    answer_waiting: bool,
    /// The thread has taken something out that the socket does not have yet.
    writing: bool,
    /// Nothing is added any more. What waits is still written.
    closed: bool,
}

impl State {
    fn has_room(&self, bytes: usize, max_events: usize, max_bytes: usize) -> bool {
        // An event that is too long by itself still gets through on its own.
        self.events == 0 || (self.events < max_events && self.event_bytes + bytes <= max_bytes)
    }
}

#[derive(Default)]
struct Queue {
    state: Mutex<State>,
    changed: Condvar,
}

/// Where the events for a client go. Never waits for the client.
#[derive(Clone)]
pub(crate) struct EventQueue(Arc<Queue>);

impl EventQueue {
    /// Adds an event: one JSON object, without the end of the line.
    pub(crate) fn push(&self, event: String) {
        let mut state = self.0.state.lock().unwrap();
        if state.closed {
            return;
        }
        let limit = if state.full { 2 } else { 1 };
        let (max_events, max_bytes) = (MAX_EVENTS / limit, MAX_EVENT_BYTES / limit);
        state.full = !state.has_room(event.len(), max_events, max_bytes);
        if !state.full {
            state.events += 1;
            state.event_bytes += event.len();
            state.entries.push_back(Entry::Event(event));
        } else if let Some(Entry::Dropped(count)) = state.entries.back_mut() {
            *count += 1;
        } else {
            state.entries.push_back(Entry::Dropped(1));
        }
        self.0.changed.notify_all();
    }
}

/// Tells whether a client has yet to read something, without keeping its queue.
pub(crate) struct Unwritten(Weak<Queue>);

impl Unwritten {
    pub(crate) fn any(&self) -> bool {
        self.0.upgrade().is_some_and(|queue| {
            let state = queue.state.lock().unwrap();
            state.writing || !state.entries.is_empty()
        })
    }
}

/// Everything that is written to one client. The connection ends after what still
/// waits when this is dropped, or when `writer` is shut down.
pub(crate) struct ClientWriter(Arc<Queue>);

impl ClientWriter {
    pub(crate) fn start(writer: Arc<LocalWriter>) -> Self {
        let queue = Arc::new(Queue::default());
        let written = queue.clone();
        std::thread::spawn(move || write_queue(&written, &writer));
        Self(queue)
    }

    pub(crate) fn events(&self) -> EventQueue {
        EventQueue(self.0.clone())
    }

    pub(crate) fn unwritten(&self) -> Unwritten {
        Unwritten(Arc::downgrade(&self.0))
    }

    /// Writes the answer to a command, after the events that came before it. Waits
    /// until the client has it, so that one that only asks cannot fill the memory.
    pub(crate) fn answer(&self, answer: String) -> io::Result<()> {
        let mut state = self.0.state.lock().unwrap();
        if !state.closed {
            state.entries.push_back(Entry::Answer(answer));
            state.answer_waiting = true;
            self.0.changed.notify_all();
        }
        while state.answer_waiting && !state.closed {
            state = self.0.changed.wait(state).unwrap();
        }
        if state.closed {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        Ok(())
    }
}

impl Drop for ClientWriter {
    fn drop(&mut self) {
        self.0.state.lock().unwrap().closed = true;
        self.0.changed.notify_all();
    }
}

fn write_queue(queue: &Queue, mut writer: &LocalWriter) {
    while let Some((batch, has_answer)) = next_batch(queue) {
        let written = writer.write_all(&batch).and_then(|_| writer.flush());
        let mut state = queue.state.lock().unwrap();
        state.writing = false;
        if written.is_err() {
            state.closed = true;
            state.entries.clear();
        }
        if has_answer {
            state.answer_waiting = false;
        }
        queue.changed.notify_all();
    }
}

/// Waits for something to write. `None` when there will be nothing more.
fn next_batch(queue: &Queue) -> Option<(Vec<u8>, bool)> {
    let mut state = queue.state.lock().unwrap();
    while state.entries.is_empty() && !state.closed {
        state = queue.changed.wait(state).unwrap();
    }
    state.writing = !state.entries.is_empty();
    let mut batch = Vec::new();
    while batch.len() < BATCH_BYTES {
        let has_answer = match state.entries.pop_front() {
            None => break,
            Some(Entry::Answer(line)) => {
                batch.extend_from_slice(line.as_bytes());
                true
            }
            Some(Entry::Event(line)) => {
                state.events -= 1;
                state.event_bytes -= line.len();
                batch.extend_from_slice(line.as_bytes());
                false
            }
            Some(Entry::Dropped(count)) => {
                let event = serde_json::json!({"event": "dropped", "data": {"count": count}});
                batch.extend_from_slice(event.to_string().as_bytes());
                false
            }
        };
        batch.push(b'\n');
        if has_answer {
            return Some((batch, true));
        }
    }
    (!batch.is_empty()).then_some((batch, false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::LocalStream;
    use std::io::{BufRead, BufReader};
    use std::time::{Duration, Instant};

    fn client() -> (LocalStream, ClientWriter, Weak<LocalWriter>) {
        let (client, server) = LocalStream::pair().unwrap();
        let writer = Arc::new(server.into_split().unwrap().1);
        let weak = Arc::downgrade(&writer);
        (client, ClientWriter::start(writer), weak)
    }

    /// Whether the thread that writes to a client ends.
    fn ends(writer: &Weak<LocalWriter>) -> bool {
        let end = Instant::now() + Duration::from_secs(20);
        while writer.strong_count() > 0 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        writer.strong_count() == 0
    }

    /// Fills the socket, and leaves the thread waiting in the middle of a write.
    fn block(out: &ClientWriter) {
        for _ in 0..40 {
            out.events().push("x".repeat(100_000));
        }
        std::thread::sleep(Duration::from_millis(100));
        assert!(out.0.state.lock().unwrap().events > 0);
    }

    #[test]
    fn what_waits_is_limited_by_count_and_by_bytes() {
        for (events, bytes) in [(300_000, 1), (300, 1024 * 1024)] {
            let (client, out, _writer) = client();
            let queue = out.events();
            for _ in 0..events {
                queue.push("x".repeat(bytes));
                let state = out.0.state.lock().unwrap();
                assert!(state.events <= MAX_EVENTS && state.event_bytes <= MAX_EVENT_BYTES);
                assert!(state.entries.len() <= 2 * MAX_EVENTS);
            }
            drop(client);
        }
    }

    #[test]
    fn a_long_event_gets_through_when_nothing_else_waits() {
        let (client, out, _writer) = client();
        out.events().push("x".repeat(MAX_EVENT_BYTES + 1));
        let mut line = String::new();
        BufReader::new(client).read_line(&mut line).unwrap();
        assert_eq!(line.len(), MAX_EVENT_BYTES + 2);
    }

    #[test]
    fn what_waits_is_written_before_the_connection_ends() {
        let (client, out, writer) = client();
        for i in 0..5000 {
            out.events().push(format!("{i} {}", "x".repeat(100)));
        }
        drop(out);
        let lines: Vec<String> = BufReader::new(client)
            .lines()
            .map_while(Result::ok)
            .collect();
        assert_eq!(lines.len(), 5000);
        assert!(lines[4999].starts_with("4999 "));
        assert!(ends(&writer));
    }

    #[test]
    fn the_thread_ends_when_the_client_goes_away() {
        let (client, out, writer) = client();
        block(&out);
        drop(client);
        assert!(ends(&writer));
        assert!(out.answer("{}".into()).is_err());
    }

    #[test]
    fn the_thread_ends_when_the_connection_is_shut_down() {
        let (client, out, writer) = client();
        block(&out);
        let asking = std::thread::spawn(move || out.answer("{}".into()));
        std::thread::sleep(Duration::from_millis(100));
        writer.upgrade().unwrap().shutdown().unwrap();
        assert!(asking.join().unwrap().is_err());
        assert!(ends(&writer));
        drop(client);
    }
}

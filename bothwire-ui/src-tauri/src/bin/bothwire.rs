//! Bothwire CLI — standalone serial terminal command-line interface.
//!
//! This binary shares the Rust backend modules (serial, hex_store, decoders, etc.)
//! with the Tauri GUI app and provides command-line access to serial ports.

use app_lib::config_file::ConfigFile;
use app_lib::decoders::{DecoderEngine, Direction};
use app_lib::discovery;
use app_lib::hex_store::HexStore;
use app_lib::logger::SessionLogger;
use app_lib::script_server::{ReceiveBuffer, RxObservers, ScriptServer};
use app_lib::serial::{self, SerialConfig, SerialSession};
use app_lib::session::SessionWriter;

use app_lib::ipc::{self, LocalStream, LocalWriter};
use clap::{ArgAction, CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};
use clap_complete::{generate, Shell};
use crossterm::terminal;
use serde_json::json;
use std::collections::HashSet;
use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

// ─── CLI config ──────────────────────────────────────────────────────────────

/// Persistent CLI defaults, stored in `cli.json` in the config directory.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
struct CliConfig {
    #[serde(default)]
    default_baud: Option<u32>,
    #[serde(default)]
    default_data_bits: Option<u8>,
    #[serde(default)]
    default_stop_bits: Option<u8>,
    #[serde(default)]
    default_parity: Option<String>,
    #[serde(default)]
    default_flow_control: Option<String>,
    #[serde(default)]
    json_output: Option<bool>,
}

impl CliConfig {
    fn config_path() -> PathBuf {
        app_lib::config_dir::config_path("cli.json")
    }

    /// The defaults, and the file to save them to. A damaged file is reported
    /// on stderr (gh #384), and so is a value that `settings set` refuses.
    fn load() -> (Self, ConfigFile) {
        let (mut config, file): (Self, _) = ConfigFile::read(Self::config_path());
        if let Some(problem) = file.problem() {
            problem.say();
        }
        for problem in config.drop_unusable() {
            // Not `eprintln!`, which panics when nothing reads stderr.
            let _ = writeln!(
                io::stderr(),
                "{problem} The value in {} is ignored. Change it with 'bothwire settings set'.",
                Self::config_path().display()
            );
        }
        (config, file)
    }

    /// Take out the values that no command can use, and say why. clap panics
    /// on a default that its option does not accept.
    fn drop_unusable(&mut self) -> Vec<String> {
        let mut problems = Vec::new();
        for key in SETTINGS {
            if let Some(Err(e)) = self.get(key).map(|value| check_setting(key, &value)) {
                problems.push(e);
                self.put(key, None);
            }
        }
        problems
    }

    /// A value as it is written on the command line.
    fn get(&self, key: &str) -> Option<String> {
        match key {
            "default_baud" => self.default_baud.map(|v| v.to_string()),
            "default_data_bits" => self.default_data_bits.map(|v| v.to_string()),
            "default_stop_bits" => self.default_stop_bits.map(|v| v.to_string()),
            "default_parity" => self.default_parity.clone(),
            "default_flow_control" => self.default_flow_control.clone(),
            "json_output" => self.json_output.map(|v| v.to_string()),
            _ => None,
        }
    }

    /// The opposite of `get`, for a value that `check_setting` accepts.
    fn put(&mut self, key: &str, value: Option<&str>) {
        match key {
            "default_baud" => self.default_baud = value.and_then(|v| v.parse().ok()),
            "default_data_bits" => self.default_data_bits = value.and_then(|v| v.parse().ok()),
            "default_stop_bits" => self.default_stop_bits = value.and_then(|v| v.parse().ok()),
            "default_parity" => self.default_parity = value.map(str::to_string),
            "default_flow_control" => self.default_flow_control = value.map(str::to_string),
            "json_output" => self.json_output = value.and_then(|v| v.parse().ok()),
            _ => {}
        }
    }
}

/// The keys of `bothwire settings`.
const SETTINGS: [&str; 6] = [
    "default_baud",
    "default_data_bits",
    "default_stop_bits",
    "default_parity",
    "default_flow_control",
    "json_output",
];

/// Whether a command can use `value` for `key`, one of `SETTINGS`.
fn check_setting(key: &str, value: &str) -> Result<(), String> {
    let one_of = |values: &[&str]| values.contains(&value);
    let (usable, accepted) = match key {
        "default_baud" => (
            value.parse::<u32>().is_ok_and(|baud| baud > 0),
            "a whole number from 1 to 4294967295",
        ),
        "default_data_bits" => (one_of(&["5", "6", "7", "8"]), "5, 6, 7 or 8"),
        "default_stop_bits" => (one_of(&["1", "2"]), "1 or 2"),
        "default_parity" => (one_of(&["none", "odd", "even"]), "none, odd or even"),
        "default_flow_control" => (
            one_of(&["none", "hardware", "software"]),
            "none, hardware or software",
        ),
        _ => (one_of(&["true", "false"]), "true or false"),
    };
    if usable {
        Ok(())
    } else {
        Err(format!("{key} can't be {value:?}: it must be {accepted}."))
    }
}

/// The setting behind an option, by the option's id in clap.
fn setting_of(option: &str) -> Option<&'static str> {
    Some(match option {
        "baud" | "baud_a" | "baud_b" => "default_baud",
        "data_bits" => "default_data_bits",
        "stop_bits" => "default_stop_bits",
        "parity" => "default_parity",
        "flow_control" => "default_flow_control",
        "json" => "json_output",
        _ => return None,
    })
}

/// `command` and its subcommands, with the values of `bothwire settings` in
/// place of the built-in defaults (gh #431). As the parser's own defaults, they
/// give way to every option that is given, whatever its value.
fn with_settings(command: clap::Command, config: &CliConfig) -> clap::Command {
    command
        .mut_subcommands(|sub| with_settings(sub, config))
        .mut_args(|mut arg| {
            let Some(key) = setting_of(arg.get_id().as_str()) else {
                return arg;
            };
            if key == "json_output" {
                // `--json=false` is for text when the setting is true.
                arg = arg
                    .action(ArgAction::Set)
                    .num_args(0..=1)
                    .require_equals(true)
                    .value_name("true|false")
                    .default_missing_value("true")
                    .default_value("false")
                    .hide_default_value(true)
                    .hide_possible_values(true);
            } else if arg.get_default_values().is_empty() {
                // `config update` leaves alone what it is not given.
                return arg;
            }
            let help = arg.get_help().map(|h| h.to_string()).unwrap_or_default();
            arg = arg.help(format!("{help} [setting: {key}]"));
            match config.get(key) {
                // clap wants a default that lives as long as the process.
                Some(value) => arg.default_value(&*value.leak()),
                None => arg,
            }
        })
}

fn parse_command_line(config: &CliConfig) -> Cli {
    let matches = with_settings(Cli::command(), config).get_matches();
    Cli::from_arg_matches(&matches).unwrap_or_else(|e| e.exit())
}

// ─── Socket client ───────────────────────────────────────────────────────────

/// Send a JSON command to a Unix domain socket and return the response.
/// How this process introduces itself on a session socket (gh #221), so the
/// app's activity log can say "bothwire (pid 8421)" instead of "1 client".
fn client_hello_line() -> String {
    serde_json::json!({
        "cmd": "client_hello",
        "name": "bothwire",
        "kind": "cli",
        "pid": std::process::id(),
    })
    .to_string()
}

fn send_socket_command(
    socket_path: &str,
    cmd: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    send_socket_command_within(socket_path, cmd, SOCKET_REQUEST_TIMEOUT)
}

/// How long a command that answers at once may take.
const SOCKET_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Deadline for a command the session itself waits up to `wait` seconds on
/// (`wait_for`): past the session's own timeout, so the session gets to answer.
/// A fixed 10 s here cut every longer `bothwire receive --timeout` short (gh #363).
fn wait_deadline(wait: f64) -> Duration {
    const GRACE: Duration = Duration::from_secs(5);
    Duration::try_from_secs_f64(wait)
        .ok()
        .and_then(|w| w.checked_add(GRACE))
        .unwrap_or(SOCKET_REQUEST_TIMEOUT)
        .max(SOCKET_REQUEST_TIMEOUT)
}

fn send_socket_command_within(
    socket_path: &str,
    cmd: &serde_json::Value,
    deadline: Duration,
) -> Result<serde_json::Value, String> {
    let mut stream = LocalStream::connect(socket_path).map_err(|e| {
        // A lingering socket file with no listener yields ECONNREFUSED, not
        // ENOENT — map both to a clear "not running" message instead of a raw
        // errno (gh #172, shared with the MCP via `ipc::error_means_not_running`).
        if ipc::error_means_not_running(e.kind()) {
            format!(
                "Nothing is listening at {} — the Bothwire app or session isn't running \
                 (the socket file may be stale). Start the app, or a headless session \
                 with 'bothwire direct <port>'.",
                socket_path
            )
        } else {
            format!("Socket connect error: {}", e)
        }
    })?;

    // Introduce ourselves first on a *session* socket — nothing else keeps an
    // activity log, and anything else would just answer "Unknown command". The
    // hello's own reply is skipped below (gh #221). Keyed off the address
    // *shape*: "not the app socket" also matched every test fixture.
    let says_hello = ipc::session_id_from_socket_path(socket_path).is_some();
    let mut msg = String::new();
    if says_hello {
        msg.push_str(&client_hello_line());
        msg.push('\n');
    }
    msg.push_str(&serde_json::to_string(cmd).map_err(|e| format!("Encode error: {}", e))?);
    msg.push('\n');
    stream
        .write_all(msg.as_bytes())
        .map_err(|e| format!("Socket write error: {}", e))?;

    // Read on a thread and wait for it here, rather than with a socket read
    // timeout: that has no effect on Windows pipes, and on Unix it bounds each
    // read, not the answer. A read abandoned at the deadline ends with the
    // process.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut lines = io::BufReader::new(stream)
            .lines()
            .filter(|l| !matches!(l, Ok(l) if l.trim().is_empty()));
        if says_hello {
            // The hello's ack; a failure shows up again on the next line.
            lines.next();
        }
        let _ = tx.send(lines.next());
    });
    let line = match rx.recv_timeout(deadline) {
        Ok(Some(Ok(line))) => line,
        Ok(Some(Err(e))) => return Err(format!("Socket read error: {}", e)),
        Ok(None) => return Err("Connection closed without a response".into()),
        Err(_) => return Err("Socket read timeout".into()),
    };
    serde_json::from_str(&line).map_err(|e| format!("JSON parse error: {}", e))
}

/// Address of the app-level control socket (Unix domain socket on Unix, named
/// pipe on Windows). See [`app_lib::ipc`].
fn app_socket_path() -> String {
    ipc::app_socket_path()
}

/// Send a JSON command to the app-level control socket.
fn send_app_command(cmd: &serde_json::Value) -> Result<serde_json::Value, String> {
    let path = app_socket_path();
    if !ipc::socket_available(&path) {
        return Err(format!("Bothwire app is not running ({} not found)", path));
    }
    send_socket_command(&path, cmd)
}

/// True if the app control socket exists — callers can choose to fall
/// back to headless discovery when this returns false.
fn app_socket_available() -> bool {
    ipc::socket_available(&app_socket_path())
}

// ─── Streaming socket client ─────────────────────────────────────────────────
//
// Persistent Unix-domain socket client that stays connected and multiplexes
// pushed events (`{"event": ...}`) with normal command responses
// (`{"ok": ...}`). A background thread reads from the socket, accumulates
// bytes into a line buffer, and dispatches each complete JSON line to either
// the event or response callback.

type EventCb = Box<dyn Fn(&serde_json::Value) + Send + 'static>;
type DisconnectCb = Box<dyn Fn() + Send + 'static>;

struct StreamingSocketClient {
    socket_path: String,
    /// Writer side. Stays Some while connected; taken on disconnect so
    /// subsequent `send` calls are no-ops.
    writer: Arc<Mutex<Option<LocalWriter>>>,
    reader_handle: Option<std::thread::JoinHandle<()>>,
    running: Arc<AtomicBool>,
}

impl StreamingSocketClient {
    fn new(socket_path: &str) -> Self {
        Self {
            socket_path: socket_path.to_string(),
            writer: Arc::new(Mutex::new(None)),
            reader_handle: None,
            running: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Connect, then spawn a reader thread that invokes `on_event`/`on_response`
    /// for each newline-delimited JSON line; `on_disconnect` fires on EOF/error.
    fn connect(
        &mut self,
        on_event: EventCb,
        on_response: EventCb,
        on_disconnect: DisconnectCb,
    ) -> Result<(), String> {
        let stream = LocalStream::connect(&self.socket_path)
            .map_err(|e| format!("Socket connect error: {}", e))?;

        // Use a read timeout so the reader thread can check `running` periodically.
        stream
            .set_read_timeout(Some(Duration::from_millis(250)))
            .ok();
        // Windows named pipes have no read timeout; poll in nonblocking mode
        // instead so the reader thread observes `running` and disconnect() can
        // join it. Safe here because the loop uses raw reads (not BufReader).
        #[cfg(windows)]
        stream.set_nonblocking(true).ok();

        let (reader_stream, writer_half) = stream
            .into_split()
            .map_err(|e| format!("Socket split error: {}", e))?;
        *self.writer.lock().unwrap() = Some(writer_half);
        self.running.store(true, Ordering::SeqCst);
        let running = self.running.clone();

        let handle = std::thread::spawn(move || {
            let mut buf = [0u8; 65536];
            let mut line_buf: Vec<u8> = Vec::new();
            let mut reader = reader_stream;
            loop {
                if !running.load(Ordering::SeqCst) {
                    break;
                }
                match reader.read(&mut buf) {
                    // On Windows the reader runs nonblocking (PIPE_NOWAIT), where a
                    // no-data read returns Ok(0) and a real disconnect returns an
                    // Err (broken pipe). On Unix (blocking) Ok(0) is genuine EOF.
                    Ok(0) => {
                        #[cfg(windows)]
                        {
                            std::thread::sleep(Duration::from_millis(20));
                            continue;
                        }
                        #[cfg(not(windows))]
                        break;
                    }
                    Ok(n) => {
                        line_buf.extend_from_slice(&buf[..n]);
                        // Process complete lines
                        while let Some(pos) = line_buf.iter().position(|&b| b == b'\n') {
                            let line_bytes: Vec<u8> = line_buf.drain(..=pos).collect();
                            let line_str = match std::str::from_utf8(&line_bytes[..pos]) {
                                Ok(s) => s.trim(),
                                Err(_) => continue,
                            };
                            if line_str.is_empty() {
                                continue;
                            }
                            let parsed: serde_json::Value = match serde_json::from_str(line_str) {
                                Ok(v) => v,
                                Err(_) => continue,
                            };
                            if parsed.get("event").is_some() {
                                on_event(&parsed);
                            } else if parsed.get("ok").is_some() {
                                on_response(&parsed);
                            }
                        }
                    }
                    Err(ref e)
                        if e.kind() == io::ErrorKind::WouldBlock
                            || e.kind() == io::ErrorKind::TimedOut =>
                    {
                        // Nonblocking poll (Windows) would hot-spin without this;
                        // negligible added latency on Unix's blocking 250ms read.
                        std::thread::sleep(Duration::from_millis(20));
                        continue;
                    }
                    Err(_) => break,
                }
            }
            running.store(false, Ordering::SeqCst);
            on_disconnect();
        });
        self.reader_handle = Some(handle);
        Ok(())
    }

    /// Send a JSON command (fire-and-forget).
    fn send(&self, cmd: &serde_json::Value) -> Result<(), String> {
        let mut guard = self.writer.lock().unwrap();
        let w = guard.as_mut().ok_or_else(|| "Not connected".to_string())?;
        let mut msg = serde_json::to_string(cmd).map_err(|e| format!("Encode error: {}", e))?;
        msg.push('\n');
        w.write_all(msg.as_bytes())
            .map_err(|e| format!("Socket write error: {}", e))?;
        w.flush().ok();
        Ok(())
    }

    fn subscribe(&self, channels: &[&str]) -> Result<(), String> {
        self.send(&json!({"cmd": "subscribe", "channels": channels}))
    }

    fn unsubscribe(&self) -> Result<(), String> {
        self.send(&json!({"cmd": "unsubscribe"}))
    }

    fn disconnect(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        // Close the writer to unblock the reader thread.
        if let Some(w) = self.writer.lock().unwrap().take() {
            let _ = w.shutdown();
        }
        if let Some(h) = self.reader_handle.take() {
            let _ = h.join();
        }
    }
}

/// Discover the socket path for a session, by ID or by default.
///
/// The default is the app's: the session selected in its window or with
/// `bothwire sessions select`. Without the app, or with nothing selected in it,
/// it is the only session there is. Taking the first socket found, as this
/// once did, sent to an arbitrary device (gh #357).
fn find_session_socket(session_id: Option<&str>) -> Result<String, String> {
    if let Some(id) = session_id {
        let path = ipc::session_socket_path(id);
        if ipc::socket_available(&path) {
            return Ok(path);
        }
        return Err(format!("Session socket not found: {}", path));
    }

    if let Ok(resp) = send_app_command(&json!({"cmd": "active_session"})) {
        if let Some(id) = resp["session_id"].as_str() {
            let path = ipc::session_socket_path(id);
            if ipc::socket_available(&path) {
                return Ok(path);
            }
            return Err(format!(
                "The session selected in Bothwire, {}, is not a serial session. Pass --session <id>.",
                resp["session"]["name"].as_str().unwrap_or(id)
            ));
        }
    }

    let found = discovery::discover(&HashSet::new(), discovery::PROBE_TIMEOUT).sessions;
    if found.is_empty() {
        return Err(
            "No active bothwire session found. Start one with 'bothwire direct <port>' or run the Bothwire app."
                .into(),
        );
    }
    discovery::only_session(&found, "pass --session <id>").map(|id| ipc::session_socket_path(&id))
}

// ─── Clap definitions ────────────────────────────────────────────────────────

#[derive(Parser)]
#[command(name = "bothwire", version, about = "Bothwire CLI — serial terminal")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// List available serial ports
    Ports(PortsArgs),
    /// Open a direct serial session (headless)
    Direct(DirectArgs),
    /// Send data to a session
    Send(SendArgs),
    /// Hex dump operations
    Hex(HexArgs),
    /// Protocol decoder control
    Decoders(DecodersArgs),
    /// Serial port configuration
    Config(ConfigArgs),
    /// Your own defaults for the options marked [setting: ...] in the help
    Settings(SettingsArgs),
    /// Session info
    Info(InfoArgs),
    /// List running sessions / app status
    Status(StatusArgs),
    /// Router/sniffer — bridge two serial ports and sniff traffic
    Router(RouterArgs),
    /// Dump or clear the receive buffer
    Buffer(BufferArgs),
    /// Send a break signal
    Break(BreakArgs),
    /// Modem signal control (status, DTR, RTS)
    Modem(ModemArgs),
    /// Wait for an answer in a session, or print what it received
    Receive(ReceiveArgs),
    /// Session logging control
    Log(LogArgs),
    /// Run Python test scripts against a serial session
    Script(ScriptArgs),
    /// Stream live data from a serial session (like tail -f)
    Follow(FollowArgs),
    /// List, create, close and select sessions
    Sessions(SessionsArgs),
    /// Manage saved connection profiles
    Profiles(ProfilesArgs),
    /// Generate shell completion script
    Completions(CompletionsArgs),
    /// Modbus client — read/write registers and coils (standalone, no GUI required)
    Modbus(ModbusArgs),
}

// ── Modbus ───────────────────────────────────────────────────────────────────

use app_lib::modbus::client::{ModbusClient, TransportKind};
use app_lib::modbus::server::{DataTable, ModbusTcpServer};
use app_lib::modbus::tcp_transport::ModbusTCPTransport;
use app_lib::modbus::tcp_tunnel_transport::ModbusTCPTunnelTransport;
use app_lib::modbus::transport::SerialRTUTransport;

#[derive(clap::Args)]
struct ModbusArgs {
    #[command(subcommand)]
    action: ModbusAction,
}

#[derive(Subcommand)]
enum ModbusAction {
    /// FC03 — Read holding registers
    ReadHolding(ModbusReadArgs),
    /// FC04 — Read input registers
    ReadInput(ModbusReadArgs),
    /// FC01 — Read coils
    ReadCoils(ModbusReadArgs),
    /// FC02 — Read discrete inputs
    ReadDiscrete(ModbusReadArgs),
    /// FC06 — Write single register
    WriteRegister(ModbusWriteRegisterArgs),
    /// FC05 — Write single coil
    WriteCoil(ModbusWriteCoilArgs),
    /// FC10 — Write multiple registers
    WriteRegisters(ModbusWriteRegistersArgs),
    /// FC0F — Write multiple coils
    WriteCoils(ModbusWriteCoilsArgs),
    /// FC07 — Read exception status
    ReadException(ModbusExceptionArgs),
    /// Poll a read function at a fixed interval, streaming results as
    /// newline-delimited JSON (one event per tick).
    Poll(ModbusPollArgs),
    /// Run a Modbus TCP server simulator. Accepts incoming client
    /// connections and responds from an in-memory data table. Useful
    /// for exercising a Modbus client without real hardware.
    Serve(ModbusServeArgs),
}

/// Which read function to issue on each poll tick.
#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
enum PollKind {
    /// FC03 — holding registers
    Holding,
    /// FC04 — input registers
    Input,
    /// FC01 — coils
    Coils,
    /// FC02 — discrete inputs
    Discrete,
}

/// Shared transport + timing flags. Exactly one of --rtu / --tcp /
/// --tcp-tunnel must be set.
#[derive(clap::Args, Clone)]
struct ModbusTransportArgs {
    /// Serial port path for RTU transport (e.g. /dev/ttyUSB0)
    #[arg(
        long,
        conflicts_with_all = ["tcp", "tcp_tunnel"],
        required_unless_present_any = ["tcp", "tcp_tunnel"],
    )]
    rtu: Option<String>,

    /// TCP host[:port] for Modbus TCP transport with MBAP header
    /// (default port 502)
    #[arg(
        long,
        conflicts_with_all = ["rtu", "tcp_tunnel"],
        required_unless_present_any = ["rtu", "tcp_tunnel"],
    )]
    tcp: Option<String>,

    /// TCP host[:port] for RTU-over-TCP (TCP Tunnel) transport — raw RTU
    /// frames over a TCP socket, as used by Moxa/Lantronix Ethernet-to-serial
    /// gateways. No MBAP header, CRC16 like serial RTU (default port 502)
    #[arg(
        long = "tcp-tunnel",
        conflicts_with_all = ["rtu", "tcp"],
        required_unless_present_any = ["rtu", "tcp"],
    )]
    tcp_tunnel: Option<String>,

    /// Baud rate (RTU only)
    #[arg(long, default_value_t = 115200)]
    baud: u32,

    /// Data bits (RTU only)
    #[arg(long, default_value_t = 8)]
    data_bits: u8,

    /// Stop bits (RTU only)
    #[arg(long, value_enum, default_value_t = StopBitsOption::One)]
    stop_bits: StopBitsOption,

    /// Parity (RTU only)
    #[arg(long, value_enum, default_value_t = ParityOption::None)]
    parity: ParityOption,

    /// Modbus unit ID (slave address)
    #[arg(long, short = 'u', default_value_t = 1)]
    unit: u8,

    /// Request timeout in milliseconds
    #[arg(long, default_value_t = 1000)]
    timeout: u64,

    /// Number of retries on timeout/error
    #[arg(long, default_value_t = 0)]
    retries: usize,

    /// Output as JSON
    #[arg(long)]
    json: bool,
}

#[derive(clap::Args)]
struct ModbusReadArgs {
    /// Starting address (0-based)
    address: u16,

    /// Number of items to read (registers or coils)
    #[arg(long, short, default_value_t = 1)]
    count: u16,

    #[command(flatten)]
    transport: ModbusTransportArgs,
}

#[derive(clap::Args)]
struct ModbusWriteRegisterArgs {
    /// Register address (0-based)
    address: u16,

    /// Register value (decimal, or 0x-prefixed hex)
    value: String,

    #[command(flatten)]
    transport: ModbusTransportArgs,
}

#[derive(clap::Args)]
struct ModbusWriteCoilArgs {
    /// Coil address (0-based)
    address: u16,

    /// Coil value: on/off/1/0/true/false
    value: String,

    #[command(flatten)]
    transport: ModbusTransportArgs,
}

#[derive(clap::Args)]
struct ModbusWriteRegistersArgs {
    /// Starting register address (0-based)
    address: u16,

    /// Comma-separated values (decimal, or 0x-prefixed hex)
    values: String,

    #[command(flatten)]
    transport: ModbusTransportArgs,
}

#[derive(clap::Args)]
struct ModbusWriteCoilsArgs {
    /// Starting coil address (0-based)
    address: u16,

    /// Comma-separated booleans (on/off/1/0/true/false)
    values: String,

    #[command(flatten)]
    transport: ModbusTransportArgs,
}

#[derive(clap::Args)]
struct ModbusExceptionArgs {
    #[command(flatten)]
    transport: ModbusTransportArgs,
}

#[derive(clap::Args)]
struct ModbusServeArgs {
    /// Bind address for the Modbus TCP server.
    ///
    /// Default port 1502 (non-privileged) avoids needing root for the
    /// Modbus-standard port 502.
    #[arg(long, default_value = "127.0.0.1:1502")]
    bind: String,

    /// Print each request frame to stderr (hex) as it arrives.
    #[arg(long)]
    log_requests: bool,

    /// Seed holding registers: `ADDRESS=VALUE[,VALUE...]`. Can be repeated.
    /// Values accept decimal or `0x`-prefixed hex. Example:
    /// `--seed-holding 0=100,200,300`.
    #[arg(long = "seed-holding", value_name = "ADDR=VALUES")]
    seed_holding: Vec<String>,

    /// Seed input registers: `ADDRESS=VALUE[,VALUE...]`. Can be repeated.
    #[arg(long = "seed-input", value_name = "ADDR=VALUES")]
    seed_input: Vec<String>,

    /// Seed coils: `ADDRESS=BOOL[,BOOL...]` where BOOL is
    /// `on`/`off`/`1`/`0`/`true`/`false`. Can be repeated.
    #[arg(long = "seed-coils", value_name = "ADDR=BOOLS")]
    seed_coils: Vec<String>,

    /// Seed discrete inputs: same format as `--seed-coils`.
    #[arg(long = "seed-discrete", value_name = "ADDR=BOOLS")]
    seed_discrete: Vec<String>,

    /// Output as JSON (one status line per event: started, request, stopped).
    #[arg(long)]
    json: bool,
}

#[derive(clap::Args)]
struct ModbusPollArgs {
    /// Read function to issue each tick
    #[arg(value_enum)]
    kind: PollKind,

    /// Starting address (0-based)
    address: u16,

    /// Number of items to read per tick
    #[arg(long, short, default_value_t = 1)]
    count: u16,

    /// Poll interval in milliseconds
    #[arg(long, default_value_t = 1000)]
    interval_ms: u64,

    /// Stop after this many ticks (default: unlimited, until Ctrl+C)
    #[arg(long)]
    max_ticks: Option<u64>,

    #[command(flatten)]
    transport: ModbusTransportArgs,
}

/// Parse a u16 literal that may be hex (0xABCD) or decimal.
fn parse_u16_literal(s: &str) -> Result<u16, String> {
    let trimmed = s.trim();
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u16::from_str_radix(hex, 16).map_err(|e| format!("invalid hex u16 {:?}: {}", s, e))
    } else {
        trimmed
            .parse::<u16>()
            .map_err(|e| format!("invalid u16 {:?}: {}", s, e))
    }
}

/// Parse a bool-ish literal (on/off, 1/0, true/false) — case-insensitive.
fn parse_bool_literal(s: &str) -> Result<bool, String> {
    match s.trim().to_ascii_lowercase().as_str() {
        "1" | "on" | "true" | "t" | "yes" | "y" => Ok(true),
        "0" | "off" | "false" | "f" | "no" | "n" => Ok(false),
        other => Err(format!(
            "invalid boolean {:?} (expected on/off/1/0/true/false)",
            other
        )),
    }
}

fn parse_u16_list(s: &str) -> Result<Vec<u16>, String> {
    s.split(',')
        .filter(|p| !p.trim().is_empty())
        .map(parse_u16_literal)
        .collect()
}

fn parse_bool_list(s: &str) -> Result<Vec<bool>, String> {
    s.split(',')
        .filter(|p| !p.trim().is_empty())
        .map(parse_bool_literal)
        .collect()
}

/// Split `host[:port]`, defaulting to Modbus TCP port 502.
fn parse_tcp_endpoint(raw: &str) -> (String, u16) {
    if let Some((h, p)) = raw.rsplit_once(':') {
        // Reject IPv6 literals without brackets — rsplit_once picks the last
        // colon, which is correct for IPv6 only when the port is explicitly
        // set. For bare IPv6 like "::1", treat as host-only → port 502.
        if let Ok(port) = p.parse::<u16>() {
            // Strip optional brackets around IPv6 host.
            let host = h.trim_start_matches('[').trim_end_matches(']').to_string();
            return (host, port);
        }
    }
    (raw.to_string(), 502)
}

/// Build a live `ModbusClient` from the shared transport args. Returns an
/// error string suitable for stderr / JSON error output.
fn build_modbus_client(args: &ModbusTransportArgs) -> Result<std::sync::Arc<ModbusClient>, String> {
    if let Some(port) = &args.rtu {
        let config = SerialConfig {
            baud_rate: args.baud,
            data_bits: args.data_bits,
            stop_bits: args.stop_bits.as_u8(),
            parity: args.parity.to_string(),
            flow_control: "none".into(),
        };
        let serial = SerialSession::open(port, &config)?;
        let transport = SerialRTUTransport::with_default_framing(std::sync::Arc::new(serial));
        let client = ModbusClient::new(Box::new(transport), TransportKind::Rtu);
        client.set_timeout(Duration::from_millis(args.timeout));
        client.set_retries(args.retries);
        Ok(client)
    } else if let Some(endpoint) = &args.tcp {
        let (host, port) = parse_tcp_endpoint(endpoint);
        let transport = ModbusTCPTransport::new(&host, port);
        transport
            .connect(Duration::from_millis(args.timeout))
            .map_err(|e| format!("TCP connect {}:{}: {}", host, port, e))?;
        let client = ModbusClient::new(Box::new(transport), TransportKind::Tcp);
        client.set_timeout(Duration::from_millis(args.timeout));
        client.set_retries(args.retries);
        Ok(client)
    } else if let Some(endpoint) = &args.tcp_tunnel {
        let (host, port) = parse_tcp_endpoint(endpoint);
        let transport = ModbusTCPTunnelTransport::new(&host, port);
        transport
            .connect(Duration::from_millis(args.timeout))
            .map_err(|e| format!("TCP Tunnel connect {}:{}: {}", host, port, e))?;
        // RTU frames on the wire — use the RTU TransportKind so the frame
        // log doesn't try to parse MBAP headers.
        let client = ModbusClient::new(Box::new(transport), TransportKind::Rtu);
        client.set_timeout(Duration::from_millis(args.timeout));
        client.set_retries(args.retries);
        Ok(client)
    } else {
        Err("one of --rtu, --tcp, or --tcp-tunnel is required".to_string())
    }
}

/// Emit either a JSON error document or a plain-text error on stderr, then
/// exit with code 1. Centralises the failure shape across every modbus
/// subcommand — matches the rest of the CLI's `{"ok": false, "error": ...}`.
fn modbus_fail(json_output: bool, msg: impl Into<String>) -> ! {
    let msg = msg.into();
    if json_output {
        let err = json!({ "ok": false, "error": msg });
        println!("{}", serde_json::to_string_pretty(&err).unwrap());
    } else {
        eprintln!("Error: {}", msg);
    }
    std::process::exit(1);
}

fn modbus_emit_registers(json_output: bool, fc_label: &str, start_address: u16, registers: &[u16]) {
    if json_output {
        let arr: Vec<_> = registers
            .iter()
            .enumerate()
            .map(|(i, v)| {
                json!({
                    "address": start_address as u32 + i as u32,
                    "value": *v,
                    "hex": format!("0x{:04X}", v),
                })
            })
            .collect();
        let out = json!({
            "ok": true,
            "function": fc_label,
            "registers": arr,
        });
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
    } else {
        for (i, v) in registers.iter().enumerate() {
            println!("{:>5}  0x{:04X}  {}", start_address as usize + i, v, v);
        }
    }
}

fn modbus_emit_coils(json_output: bool, fc_label: &str, start_address: u16, coils: &[bool]) {
    if json_output {
        let arr: Vec<_> = coils
            .iter()
            .enumerate()
            .map(|(i, v)| {
                json!({
                    "address": start_address as u32 + i as u32,
                    "value": *v,
                })
            })
            .collect();
        let out = json!({
            "ok": true,
            "function": fc_label,
            "coils": arr,
        });
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
    } else {
        for (i, v) in coils.iter().enumerate() {
            println!(
                "{:>5}  {}",
                start_address as usize + i,
                if *v { "ON" } else { "OFF" }
            );
        }
    }
}

fn modbus_emit_ok(json_output: bool, fc_label: &str) {
    if json_output {
        let out = json!({ "ok": true, "function": fc_label });
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
    } else {
        println!("OK ({})", fc_label);
    }
}

fn run_modbus(args: &ModbusArgs) {
    match &args.action {
        ModbusAction::ReadHolding(a) => run_modbus_read(a, "FC03 Read Holding Registers", 0x03),
        ModbusAction::ReadInput(a) => run_modbus_read(a, "FC04 Read Input Registers", 0x04),
        ModbusAction::ReadCoils(a) => run_modbus_read(a, "FC01 Read Coils", 0x01),
        ModbusAction::ReadDiscrete(a) => run_modbus_read(a, "FC02 Read Discrete Inputs", 0x02),
        ModbusAction::WriteRegister(a) => run_modbus_write_register(a),
        ModbusAction::WriteCoil(a) => run_modbus_write_coil(a),
        ModbusAction::WriteRegisters(a) => run_modbus_write_registers(a),
        ModbusAction::WriteCoils(a) => run_modbus_write_coils(a),
        ModbusAction::ReadException(a) => run_modbus_read_exception(a),
        ModbusAction::Poll(a) => run_modbus_poll(a),
        ModbusAction::Serve(a) => run_modbus_serve(a),
    }
}

fn run_modbus_read(args: &ModbusReadArgs, label: &str, fc: u8) {
    let json_output = args.transport.json;
    let client = match build_modbus_client(&args.transport) {
        Ok(c) => c,
        Err(e) => modbus_fail(json_output, e),
    };

    match fc {
        0x01 => match client.read_coils(args.transport.unit, args.address, args.count) {
            Ok(coils) => modbus_emit_coils(json_output, label, args.address, &coils),
            Err(e) => modbus_fail(json_output, e.to_string()),
        },
        0x02 => match client.read_discrete_inputs(args.transport.unit, args.address, args.count) {
            Ok(coils) => modbus_emit_coils(json_output, label, args.address, &coils),
            Err(e) => modbus_fail(json_output, e.to_string()),
        },
        0x03 => {
            match client.read_holding_registers(args.transport.unit, args.address, args.count) {
                Ok(regs) => {
                    let raws: Vec<u16> = regs.iter().map(|r| r.raw_value).collect();
                    modbus_emit_registers(json_output, label, args.address, &raws)
                }
                Err(e) => modbus_fail(json_output, e.to_string()),
            }
        }
        0x04 => match client.read_input_registers(args.transport.unit, args.address, args.count) {
            Ok(regs) => {
                let raws: Vec<u16> = regs.iter().map(|r| r.raw_value).collect();
                modbus_emit_registers(json_output, label, args.address, &raws)
            }
            Err(e) => modbus_fail(json_output, e.to_string()),
        },
        _ => modbus_fail(json_output, format!("unsupported read FC 0x{:02X}", fc)),
    }
}

fn run_modbus_write_register(args: &ModbusWriteRegisterArgs) {
    let json_output = args.transport.json;
    let value = match parse_u16_literal(&args.value) {
        Ok(v) => v,
        Err(e) => modbus_fail(json_output, e),
    };
    let client = match build_modbus_client(&args.transport) {
        Ok(c) => c,
        Err(e) => modbus_fail(json_output, e),
    };
    match client.write_single_register(args.transport.unit, args.address, value) {
        Ok(()) => modbus_emit_ok(json_output, "FC06 Write Single Register"),
        Err(e) => modbus_fail(json_output, e.to_string()),
    }
}

fn run_modbus_write_coil(args: &ModbusWriteCoilArgs) {
    let json_output = args.transport.json;
    let value = match parse_bool_literal(&args.value) {
        Ok(v) => v,
        Err(e) => modbus_fail(json_output, e),
    };
    let client = match build_modbus_client(&args.transport) {
        Ok(c) => c,
        Err(e) => modbus_fail(json_output, e),
    };
    match client.write_single_coil(args.transport.unit, args.address, value) {
        Ok(()) => modbus_emit_ok(json_output, "FC05 Write Single Coil"),
        Err(e) => modbus_fail(json_output, e.to_string()),
    }
}

fn run_modbus_write_registers(args: &ModbusWriteRegistersArgs) {
    let json_output = args.transport.json;
    let values = match parse_u16_list(&args.values) {
        Ok(v) if !v.is_empty() => v,
        Ok(_) => modbus_fail(json_output, "at least one value required"),
        Err(e) => modbus_fail(json_output, e),
    };
    let client = match build_modbus_client(&args.transport) {
        Ok(c) => c,
        Err(e) => modbus_fail(json_output, e),
    };
    match client.write_multiple_registers(args.transport.unit, args.address, &values) {
        Ok(()) => modbus_emit_ok(json_output, "FC10 Write Multiple Registers"),
        Err(e) => modbus_fail(json_output, e.to_string()),
    }
}

fn run_modbus_write_coils(args: &ModbusWriteCoilsArgs) {
    let json_output = args.transport.json;
    let values = match parse_bool_list(&args.values) {
        Ok(v) if !v.is_empty() => v,
        Ok(_) => modbus_fail(json_output, "at least one value required"),
        Err(e) => modbus_fail(json_output, e),
    };
    let client = match build_modbus_client(&args.transport) {
        Ok(c) => c,
        Err(e) => modbus_fail(json_output, e),
    };
    match client.write_multiple_coils(args.transport.unit, args.address, &values) {
        Ok(()) => modbus_emit_ok(json_output, "FC0F Write Multiple Coils"),
        Err(e) => modbus_fail(json_output, e.to_string()),
    }
}

fn run_modbus_read_exception(args: &ModbusExceptionArgs) {
    let json_output = args.transport.json;
    let client = match build_modbus_client(&args.transport) {
        Ok(c) => c,
        Err(e) => modbus_fail(json_output, e),
    };
    match client.read_exception_status(args.transport.unit) {
        Ok(status) => {
            if json_output {
                let out = json!({
                    "ok": true,
                    "function": "FC07 Read Exception Status",
                    "status": status,
                    "hex": format!("0x{:02X}", status),
                    "binary": format!("0b{:08b}", status),
                });
                println!("{}", serde_json::to_string_pretty(&out).unwrap());
            } else {
                println!("status: 0x{:02X}  0b{:08b}  ({})", status, status, status);
            }
        }
        Err(e) => modbus_fail(json_output, e.to_string()),
    }
}

// ── Modbus poll ──────────────────────────────────────────────────────────────

fn poll_kind_label(kind: PollKind) -> &'static str {
    match kind {
        PollKind::Holding => "FC03 Read Holding Registers",
        PollKind::Input => "FC04 Read Input Registers",
        PollKind::Coils => "FC01 Read Coils",
        PollKind::Discrete => "FC02 Read Discrete Inputs",
    }
}

#[allow(clippy::too_many_arguments)] // formats one poll event from its many independent fields
fn modbus_emit_poll_event(
    json_output: bool,
    kind: PollKind,
    label: &str,
    unit: u8,
    address: u16,
    count: u16,
    tick: u64,
    duration_ms: u64,
    result: Result<Vec<serde_json::Value>, String>,
) {
    let timestamp = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    if json_output {
        let line = match &result {
            Ok(items) => {
                let key = match kind {
                    PollKind::Holding | PollKind::Input => "registers",
                    PollKind::Coils | PollKind::Discrete => "coils",
                };
                json!({
                    "event": "modbus",
                    "data": {
                        "timestamp": timestamp,
                        "function": label,
                        "unit": unit,
                        "address": address,
                        "count": count,
                        "tick": tick,
                        "duration_ms": duration_ms,
                        key: items,
                    }
                })
            }
            Err(e) => json!({
                "event": "modbus_error",
                "data": {
                    "timestamp": timestamp,
                    "function": label,
                    "unit": unit,
                    "address": address,
                    "count": count,
                    "tick": tick,
                    "error": e,
                }
            }),
        };
        println!("{}", line);
    } else {
        match &result {
            Ok(items) => {
                println!(
                    "[{}] tick {} {} ({} ms) unit={} addr={} count={}",
                    timestamp, tick, label, duration_ms, unit, address, count
                );
                for (i, item) in items.iter().enumerate() {
                    let addr = address as usize + i;
                    match kind {
                        PollKind::Holding | PollKind::Input => {
                            let raw =
                                item.get("value").and_then(|v| v.as_u64()).unwrap_or(0) as u16;
                            println!("  {:>5}  0x{:04X}  {}", addr, raw, raw);
                        }
                        PollKind::Coils | PollKind::Discrete => {
                            let on = item.get("value").and_then(|v| v.as_bool()).unwrap_or(false);
                            println!("  {:>5}  {}", addr, if on { "ON" } else { "OFF" });
                        }
                    }
                }
            }
            Err(e) => {
                eprintln!("[{}] tick {} ERROR: {}", timestamp, tick, e);
            }
        }
        let _ = io::stdout().flush();
    }
}

fn run_modbus_poll(args: &ModbusPollArgs) {
    let json_output = args.transport.json;
    if args.interval_ms == 0 {
        modbus_fail(json_output, "--interval-ms must be > 0");
    }
    if args.count == 0 {
        modbus_fail(json_output, "--count must be > 0");
    }
    let client = match build_modbus_client(&args.transport) {
        Ok(c) => c,
        Err(e) => modbus_fail(json_output, e),
    };

    let label = poll_kind_label(args.kind);
    let unit = args.transport.unit;
    let address = args.address;
    let count = args.count;
    let interval = Duration::from_millis(args.interval_ms);
    let max_ticks = args.max_ticks;

    let running = Arc::new(AtomicBool::new(true));
    let r = running.clone();
    ctrlc::set_handler(move || {
        r.store(false, Ordering::SeqCst);
    })
    .expect("Error setting Ctrl-C handler");

    let mut tick: u64 = 0;
    while running.load(Ordering::Relaxed) {
        tick += 1;
        let start = std::time::Instant::now();
        let result: Result<Vec<serde_json::Value>, String> = match args.kind {
            PollKind::Holding => client
                .read_holding_registers(unit, address, count)
                .map(|regs| {
                    regs.iter()
                        .enumerate()
                        .map(|(i, r)| {
                            json!({
                                "address": address as u32 + i as u32,
                                "value": r.raw_value,
                                "hex": format!("0x{:04X}", r.raw_value),
                            })
                        })
                        .collect()
                })
                .map_err(|e| e.to_string()),
            PollKind::Input => client
                .read_input_registers(unit, address, count)
                .map(|regs| {
                    regs.iter()
                        .enumerate()
                        .map(|(i, r)| {
                            json!({
                                "address": address as u32 + i as u32,
                                "value": r.raw_value,
                                "hex": format!("0x{:04X}", r.raw_value),
                            })
                        })
                        .collect()
                })
                .map_err(|e| e.to_string()),
            PollKind::Coils => client
                .read_coils(unit, address, count)
                .map(|coils| {
                    coils
                        .iter()
                        .enumerate()
                        .map(|(i, v)| {
                            json!({
                                "address": address as u32 + i as u32,
                                "value": *v,
                            })
                        })
                        .collect()
                })
                .map_err(|e| e.to_string()),
            PollKind::Discrete => client
                .read_discrete_inputs(unit, address, count)
                .map(|coils| {
                    coils
                        .iter()
                        .enumerate()
                        .map(|(i, v)| {
                            json!({
                                "address": address as u32 + i as u32,
                                "value": *v,
                            })
                        })
                        .collect()
                })
                .map_err(|e| e.to_string()),
        };
        let duration_ms = start.elapsed().as_millis() as u64;
        modbus_emit_poll_event(
            json_output,
            args.kind,
            label,
            unit,
            address,
            count,
            tick,
            duration_ms,
            result,
        );

        if let Some(mx) = max_ticks {
            if tick >= mx {
                break;
            }
        }

        // Sleep in small slices so Ctrl+C is responsive even at long intervals.
        let deadline = std::time::Instant::now() + interval;
        while running.load(Ordering::Relaxed) && std::time::Instant::now() < deadline {
            let slice = Duration::from_millis(50).min(interval);
            std::thread::sleep(slice);
        }
    }
}

// ── Modbus serve ─────────────────────────────────────────────────────────────

/// Parse a seed directive of the form `ADDRESS=VAL1,VAL2,...` into its
/// starting address and the parsed vector. Returns an error string suitable
/// for `modbus_fail`.
fn parse_seed_directive<T, F>(spec: &str, parse_value: F) -> Result<(u16, Vec<T>), String>
where
    F: Fn(&str) -> Result<T, String>,
{
    let (addr_str, values_str) = spec
        .split_once('=')
        .ok_or_else(|| format!("seed must be ADDR=VALUES, got {:?}", spec))?;
    let address: u16 = parse_u16_literal(addr_str)?;
    let values: Result<Vec<T>, String> = values_str
        .split(',')
        .filter(|s| !s.trim().is_empty())
        .map(|s| parse_value(s.trim()))
        .collect();
    let values = values?;
    if values.is_empty() {
        return Err(format!("seed {:?}: at least one value required", spec));
    }
    Ok((address, values))
}

fn apply_seeds(table: &DataTable, args: &ModbusServeArgs) -> Result<(), String> {
    for spec in &args.seed_holding {
        let (addr, vals) = parse_seed_directive(spec, parse_u16_literal)?;
        if !table.write_holding(addr, &vals) {
            return Err(format!("--seed-holding {}: out of range", spec));
        }
    }
    for spec in &args.seed_input {
        let (addr, vals) = parse_seed_directive(spec, parse_u16_literal)?;
        if !table.seed_input(addr, &vals) {
            return Err(format!("--seed-input {}: out of range", spec));
        }
    }
    for spec in &args.seed_coils {
        let (addr, vals) = parse_seed_directive(spec, parse_bool_literal)?;
        if !table.write_coils(addr, &vals) {
            return Err(format!("--seed-coils {}: out of range", spec));
        }
    }
    for spec in &args.seed_discrete {
        let (addr, vals) = parse_seed_directive(spec, parse_bool_literal)?;
        if !table.seed_discrete(addr, &vals) {
            return Err(format!("--seed-discrete {}: out of range", spec));
        }
    }
    Ok(())
}

fn bytes_to_hex_upper(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2 + bytes.len().saturating_sub(1));
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 {
            s.push(' ');
        }
        s.push_str(&format!("{:02X}", b));
    }
    s
}

fn run_modbus_serve(args: &ModbusServeArgs) {
    let json_output = args.json;

    let table = DataTable::new();
    if let Err(e) = apply_seeds(&table, args) {
        modbus_fail(json_output, e);
    }

    // Install the request observer before starting so every frame is seen.
    let observer: Option<app_lib::modbus::server::FrameObserver> = if args.log_requests {
        use app_lib::modbus::server::ObservedDirection;
        let json_output_cb = json_output;
        Some(Box::new(move |dir: ObservedDirection, frame: &[u8]| {
            let hex = bytes_to_hex_upper(frame);
            let (event, label) = match dir {
                ObservedDirection::Request => ("request", "req"),
                ObservedDirection::Response => ("response", "rsp"),
            };
            if json_output_cb {
                let line = json!({
                    "event": event,
                    "frame_hex": hex,
                    "len": frame.len(),
                });
                println!("{}", line);
            } else {
                eprintln!("[{} {:>3} bytes] {}", label, frame.len(), hex);
            }
            let _ = io::stdout().flush();
        }))
    } else {
        None
    };

    let server = match ModbusTcpServer::start(&args.bind, table, observer) {
        Ok(s) => s,
        Err(e) => modbus_fail(json_output, format!("bind {}: {}", args.bind, e)),
    };

    let addr = server.local_addr();
    if json_output {
        println!(
            "{}",
            json!({
                "event": "started",
                "address": addr.to_string(),
            })
        );
    } else {
        eprintln!("Modbus TCP server listening on {}", addr);
        eprintln!("Press Ctrl+C to stop.");
    }
    let _ = io::stdout().flush();

    // Hold until Ctrl+C. `ctrlc` flips the flag; we poll on a short sleep
    // so ticket counters keep getting reported between sleeps.
    let running = Arc::new(AtomicBool::new(true));
    let r = running.clone();
    ctrlc::set_handler(move || {
        r.store(false, Ordering::SeqCst);
    })
    .expect("Error setting Ctrl-C handler");

    while running.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(100));
    }

    let conns = server.connection_count();
    let reqs = server.request_count();
    server.stop();

    if json_output {
        println!(
            "{}",
            json!({
                "event": "stopped",
                "connections": conns,
                "requests_handled": reqs,
            })
        );
    } else {
        eprintln!(
            "\nServer stopped. Connections: {}, requests handled: {}",
            conns, reqs
        );
    }
}

// ── Completions ──────────────────────────────────────────────────────────────

#[derive(clap::Args)]
struct CompletionsArgs {
    /// Shell to generate completions for
    #[arg(value_enum)]
    shell: Shell,
}

fn run_completions(args: &CompletionsArgs) {
    let mut cmd = Cli::command();
    let bin_name = cmd.get_name().to_string();
    generate(args.shell, &mut cmd, bin_name, &mut io::stdout());
}

// ── Ports ────────────────────────────────────────────────────────────────────

#[derive(clap::Args)]
struct PortsArgs {
    /// Output as JSON
    #[arg(long)]
    json: bool,
}

fn run_ports(args: &PortsArgs) {
    match serial::available_ports() {
        Ok(ports) => {
            if args.json {
                let json = serde_json::to_string_pretty(&ports).unwrap();
                println!("{}", json);
            } else if ports.is_empty() {
                println!("No serial ports found.");
            } else {
                for p in &ports {
                    let desc = p.description.as_deref().unwrap_or("");
                    let ids = match (&p.vendor_id, &p.product_id) {
                        (Some(vid), Some(pid)) => format!(" ({}:{})", vid, pid),
                        _ => String::new(),
                    };
                    if desc.is_empty() {
                        println!("{}{}", p.path, ids);
                    } else {
                        println!("{}  {}{}", p.path, desc, ids);
                    }
                }
            }
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    }
}

// ── Direct ───────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, ValueEnum)]
enum ParityOption {
    None,
    Odd,
    Even,
}

impl std::fmt::Display for ParityOption {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParityOption::None => write!(f, "none"),
            ParityOption::Odd => write!(f, "odd"),
            ParityOption::Even => write!(f, "even"),
        }
    }
}

#[derive(Debug, Clone, ValueEnum)]
enum StopBitsOption {
    #[value(name = "1")]
    One,
    #[value(name = "2")]
    Two,
}

impl StopBitsOption {
    fn as_u8(&self) -> u8 {
        match self {
            StopBitsOption::One => 1,
            StopBitsOption::Two => 2,
        }
    }
}

#[derive(Debug, Clone, ValueEnum)]
enum FlowControlOption {
    None,
    Hardware,
    Software,
}

impl std::fmt::Display for FlowControlOption {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FlowControlOption::None => write!(f, "none"),
            FlowControlOption::Hardware => write!(f, "hardware"),
            FlowControlOption::Software => write!(f, "software"),
        }
    }
}

#[derive(clap::Args)]
struct DirectArgs {
    /// Serial port path (e.g., /dev/ttyUSB0)
    port: String,

    /// Baud rate
    #[arg(long, short, default_value_t = 115200)]
    baud: u32,

    /// Data bits (5-8)
    #[arg(long, default_value_t = 8)]
    data_bits: u8,

    /// Stop bits
    #[arg(long, value_enum, default_value_t = StopBitsOption::One)]
    stop_bits: StopBitsOption,

    /// Parity
    #[arg(long, value_enum, default_value_t = ParityOption::None)]
    parity: ParityOption,

    /// Flow control
    #[arg(long, value_enum, default_value_t = FlowControlOption::None)]
    flow_control: FlowControlOption,

    /// Run in background (socket-only, no interactive terminal). Close the
    /// session with `bothwire sessions close <port>`
    #[arg(long)]
    background: bool,

    /// Enable local echo
    #[arg(long)]
    echo: bool,

    /// With --background: when the device goes away, wait for it and open it
    /// again. An interactive session ends instead
    #[arg(long)]
    reconnect: bool,

    /// Reconnect timeout in seconds
    #[arg(long, default_value_t = 30)]
    reconnect_timeout: u64,

    /// Always open the port in this process, even when the Bothwire app is
    /// running (the default is to hand the session to the app — gh #218)
    #[arg(long)]
    standalone: bool,

    /// In delegated mode, leave the session open in the app on exit
    /// (ignored with --standalone, where the session dies with the process)
    #[arg(long)]
    keep: bool,
}

/// Reopen a dropped port for `bothwire direct --reconnect`, retrying with the
/// shared exponential backoff until it comes back, the deadline passes, or the
/// process is asked to stop. Returns true if the port came back.
///
/// The reopened session is stored back into `holder` and gets a fresh reader —
/// the previous implementation tested `SerialSession::open(...).is_ok()` and
/// dropped the result on the floor, so it printed "Reconnected." while the
/// holder still had the dead session and no bytes ever arrived (gh #183).
///
/// The dead session's handle is closed before the first attempt, and each
/// attempt reopens wherever `identity` says the device is now: a handle left
/// open pins the old tty number, so the device re-enumerates under a new name
/// and `port` never comes back (gh #302).
///
/// `port` is where the session was started. After a move the holder knows
/// better, so its path is used when there is one.
fn reconnect_serial<F, C>(
    port: &str,
    identity: Option<&app_lib::reconnect::PortIdentity>,
    config: &SerialConfig,
    timeout_secs: u64,
    running: &Arc<AtomicBool>,
    holder: &Arc<Mutex<Option<SerialSession>>>,
    make_reader: &F,
) -> bool
where
    F: Fn() -> C,
    C: Fn(&[u8]) + Send + 'static,
{
    let port = match holder.lock().unwrap().as_ref() {
        Some(dead) => {
            dead.close();
            dead.status().port
        }
        None => port.to_string(),
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(timeout_secs);
    let mut attempt: u32 = 0;
    while std::time::Instant::now() < deadline && running.load(Ordering::SeqCst) {
        attempt = attempt.saturating_add(1);
        // Sleep in slices so Ctrl-C isn't stuck behind a 10 s backoff.
        let wake =
            (std::time::Instant::now() + app_lib::reconnect::backoff_delay(attempt)).min(deadline);
        while std::time::Instant::now() < wake && running.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(100));
        }
        if !running.load(Ordering::SeqCst) {
            return false;
        }
        let Some(target) = app_lib::reconnect::reopen_path(&port, identity) else {
            log::debug!("Reconnect attempt {attempt}: the device on {port} is not attached");
            continue;
        };
        match SerialSession::open(&target, config) {
            Ok(session) => {
                session.start_reader(make_reader());
                *holder.lock().unwrap() = Some(session);
                if target != port {
                    // Not `eprintln!`, which panics when nobody holds the other
                    // end of stderr any more.
                    let _ = writeln!(io::stderr(), "{port} came back as {target}.");
                }
                return true;
            }
            Err(e) => {
                log::debug!("Reconnect attempt {} for {} failed: {}", attempt, target, e);
            }
        }
    }
    false
}

// ── Delegated `bothwire direct` (gh #218) ──────────────────────────────────────
//
// When the Bothwire app is running it is the hub: it owns the ports, the reader
// threads, the hex/decoder stores, and the sidebar. A `bothwire direct` that
// opens its own port next to it is a second registry the app can't see, so the
// session is invisible in the UI (gh #186) — and since the OS hands out serial
// ports exclusively, the second opener doesn't get a degraded session, it gets
// `EBUSY` and no session at all.
//
// So the default is to *delegate*: ask the app to create the session over
// `/tmp/bothwire-app.sock`, then attach to the resulting per-session socket and
// proxy stdio through it. The session id and socket path a caller sees are the
// same either way, so `bothwire send --session …`, the MCP tools, and Python
// scripts can't tell the difference. `--standalone` forces the in-process path,
// which is also the automatic fallback when the app isn't up.

/// Liveness budget for the app pre-flight. Matches the MCP's (gh #166): long
/// enough for a busy app to answer, short enough that a `bothwire direct` against
/// a wedged app falls through to standalone in half a second rather than
/// hanging on the 10 s command timeout.
const APP_PREFLIGHT_TIMEOUT: Duration = Duration::from_millis(500);

/// True if the app control socket answers `app_status` within `timeout`.
///
/// Bounded with a worker thread + `recv_timeout` rather than
/// `set_read_timeout`, which is a **no-op for named pipes on Windows** — the
/// same reason the MCP reads through a channel. A probe that outlives the
/// timeout is abandoned, not awaited; it dies with the process.
fn probe_app_alive(socket_path: &str, timeout: Duration) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    let path = socket_path.to_string();
    std::thread::spawn(move || {
        let alive = send_socket_command(&path, &json!({"cmd": "app_status"}))
            .map(|resp| resp.get("ok").and_then(|v| v.as_bool()) == Some(true))
            .unwrap_or(false);
        let _ = tx.send(alive);
    });
    rx.recv_timeout(timeout).unwrap_or(false)
}

/// The `create_session` command that reproduces `args` inside the app.
fn build_create_session_command(args: &DirectArgs) -> serde_json::Value {
    json!({
        "cmd": "create_session",
        "type": "serial",
        "port": args.port,
        "baud": args.baud,
        "data_bits": args.data_bits,
        "stop_bits": args.stop_bits.as_u8(),
        "parity": args.parity.to_string(),
        "flow_control": args.flow_control.to_string(),
    })
}

/// Ask the app to open `args.port` and return the session id it assigns.
fn create_delegated_session(app_socket: &str, args: &DirectArgs) -> Result<String, String> {
    let resp = send_socket_command(app_socket, &build_create_session_command(args))?;
    if resp.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        return Err(resp
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("create_session failed")
            .to_string());
    }
    resp.get("session_id")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| "App accepted the session but returned no session id".to_string())
}

/// Close a delegated session in the app. Best-effort: the session may already
/// be gone (closed from the GUI, app quit), which is not an error worth
/// failing the exit path over.
fn close_delegated_session(app_socket: &str, session_id: &str) -> Result<(), String> {
    let resp = send_socket_command(
        app_socket,
        &json!({"cmd": "close_session", "session_id": session_id}),
    )?;
    if resp.get("ok").and_then(|v| v.as_bool()) == Some(true) {
        Ok(())
    } else {
        Err(resp
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("close_session failed")
            .to_string())
    }
}

/// Decode the `bytes` field of an `rx` event (uppercase hex, no separators —
/// see `push_rx_event`) back into the raw bytes to write to stdout.
fn decode_rx_event_bytes(event: &serde_json::Value) -> Option<Vec<u8>> {
    let hex = event.get("data")?.get("bytes")?.as_str()?;
    if hex.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    for pair in hex.as_bytes().chunks(2) {
        let s = std::str::from_utf8(pair).ok()?;
        out.push(u8::from_str_radix(s, 16).ok()?);
    }
    Some(out)
}

/// Format outgoing bytes for `send_hex`, which splits on whitespace.
fn hex_for_send(data: &[u8]) -> String {
    data.iter()
        .map(|b| format!("{:02X}", b))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `eprintln!` for `bothwire direct`: a line about the session's state that must
/// not end the session.
///
/// `eprintln!` panics when stderr is closed, and a background session outlives
/// whoever started it: the MCP server reads its stderr through a pipe that
/// closes when the server restarts, so the next port drop killed the session
/// and everything it had captured (gh #363).
macro_rules! status {
    ($($arg:tt)*) => {{
        let _ = writeln!(io::stderr(), $($arg)*);
    }};
}

/// What a script wrote with `log()`, from the data of a `script-log` event. Raw
/// mode needs `\r\n` between the lines.
fn script_log_text(data: &serde_json::Value, newline: &str) -> String {
    let field = |key: &str| data.get(key).and_then(|v| v.as_str()).unwrap_or("");
    let text: Vec<&str> = field("text").lines().collect();
    format!("[script:{}] {}", field("level"), text.join(newline))
}

/// Says how many events the session left out, from a `dropped` event (gh #456).
fn dropped_text(event: &serde_json::Value) -> String {
    let count = event["data"]["count"].as_u64().unwrap_or(0);
    format!("[{count} events are missing here, because this command read too slowly]")
}

fn run_direct(args: &DirectArgs) {
    // Trap termination signals *before* anything is announced on stdout. A
    // supervisor (the MCP's `serial_open`, a service manager) can stop the
    // session the instant it reads the `Session:` line, and until this handler
    // exists the default disposition kills us outright — leaving the session
    // socket file behind for the next client to hang on (gh #172, #177).
    // `ctrlc`'s `termination` feature covers SIGTERM/SIGHUP as well as SIGINT.
    //
    // Installed here rather than in either mode's runner so the guarantee holds
    // whichever path is taken (gh #218).
    let running = Arc::new(AtomicBool::new(true));
    let r = running.clone();
    ctrlc::set_handler(move || {
        r.store(false, Ordering::SeqCst);
    })
    .expect("Error setting Ctrl-C handler");

    if !args.standalone {
        let app_socket = app_socket_path();
        if probe_app_alive(&app_socket, APP_PREFLIGHT_TIMEOUT) {
            run_direct_delegated(args, &app_socket, &running);
            return;
        }
    }
    run_direct_standalone(args, &running);
}

/// Ctrl+], which leaves an interactive session as in telnet, miniterm and the
/// ESP-IDF monitor. Ctrl+C is for the device (gh #430).
const EXIT_KEY: u8 = 0x1d;

/// The bytes to send from one read of stdin, and whether the exit key ended it.
/// Piped input has no exit key: there it is a byte like any other.
fn before_exit_key(data: &[u8], keyboard: bool) -> (&[u8], bool) {
    match data.iter().position(|b| keyboard && *b == EXIT_KEY) {
        Some(at) => (&data[..at], true),
        None => (data, false),
    }
}

/// Hand what is typed to `send` until the exit key or the end of the input.
/// The thread may be parked in a read; it then ends with the process.
fn spawn_stdin_pump(
    running: &Arc<AtomicBool>,
    echo: bool,
    mut send: impl FnMut(&[u8]) -> Result<(), String> + Send + 'static,
) {
    let running = running.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 256];
        let stdin = io::stdin();
        let keyboard = stdin.is_terminal();
        while running.load(Ordering::SeqCst) {
            let n = match stdin.lock().read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            let (data, exit) = before_exit_key(&buf[..n], keyboard);
            if !data.is_empty() {
                match send(data) {
                    Ok(()) if echo => {
                        let _ = io::stdout().write_all(data);
                        let _ = io::stdout().flush();
                    }
                    Ok(()) => {}
                    // Read on: the exit key must still work.
                    Err(e) => status!("\r\nWrite error: {}\r", e),
                }
            }
            if exit {
                running.store(false, Ordering::SeqCst);
            }
        }
    });
}

/// Create the session in the running app and proxy stdio to it.
///
/// Deliberately does **not** fall back to standalone when creation fails: the
/// most likely failure is "that port is already open in the app", and quietly
/// opening it a second time in this process is exactly the byte-splitting bug
/// the delegation exists to avoid.
fn run_direct_delegated(args: &DirectArgs, app_socket: &str, running: &Arc<AtomicBool>) {
    if args.reconnect {
        status!(
            "Note: --reconnect is the app's auto-reconnect setting in delegated mode. \
             Pass --standalone for CLI-managed reconnection."
        );
    }

    let session_id = match create_delegated_session(app_socket, args) {
        Ok(id) => id,
        Err(e) => {
            // Deliberately neutral about *why* the app refused — it may be a
            // port conflict, a missing device, or a permissions problem, and
            // guessing produced "the app owns that port" for a plain typo.
            status!("Error: {}", e);
            status!(
                "The app declined to open {}. Pass --standalone to try opening \
                 it in this process instead.",
                args.port
            );
            std::process::exit(1);
        }
    };
    let socket_path = ipc::session_socket_path(&session_id);

    if args.background {
        // Same first line as standalone mode: the MCP's `serial_open`
        // parses "Session: <id>" off stdout to adopt the child (gh #165).
        // Best-effort `writeln!` rather than `println!` for the same reason as
        // standalone mode: a supervisor that stops reading turns the next
        // `println!` into an EPIPE panic (gh #177).
        let mut out = io::stdout();
        let _ = writeln!(out, "Session: {}", session_id);
        let _ = writeln!(out, "Socket: {}", socket_path);
        let _ = writeln!(out, "Port: {} @ {} baud", args.port, args.baud);
        let _ = writeln!(out, "Host: Bothwire app (delegated)");
        let _ = writeln!(out, "Press Ctrl+C to stop.");
        let _ = out.flush();
        run_delegated_background(&socket_path, running);
    } else {
        status!(
            "Connected to {} @ {} baud via the running Bothwire app (session {}). \
             Press Ctrl+] to exit.",
            args.port,
            args.baud,
            session_id
        );
        run_delegated_interactive(&socket_path, args.echo, running);
    }

    if args.keep {
        status!("Session {} left running in the app.", session_id);
    } else if let Err(e) = close_delegated_session(app_socket, &session_id) {
        status!("Note: could not close session {}: {}", session_id, e);
    }
}

/// Background delegated mode: hold one connection open and watch the session.
///
/// A held connection rather than repeated one-shot probes on purpose — every
/// connect/disconnect churns the session's attached-client count and would
/// strobe the GUI's "driven by an outside client" indicator (gh #182).
fn run_delegated_background(socket_path: &str, running: &Arc<AtomicBool>) {
    let mut client = StreamingSocketClient::new(socket_path);
    let connected = Arc::new(Mutex::new(true));

    let seen = connected.clone();
    let on_event: EventCb = Box::new(|_event| {});
    let on_response: EventCb = Box::new(move |response| {
        if let Some(state) = response.get("connected").and_then(|v| v.as_bool()) {
            *seen.lock().unwrap() = state;
        }
    });
    let gone = running.clone();
    let on_disconnect: DisconnectCb = Box::new(move || {
        gone.store(false, Ordering::SeqCst);
    });

    if let Err(e) = client.connect(on_event, on_response, on_disconnect) {
        status!("Error: {}", e);
        std::process::exit(1);
    }

    let mut last_poll = std::time::Instant::now();
    while running.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(100));
        if last_poll.elapsed() >= Duration::from_secs(2) {
            last_poll = std::time::Instant::now();
            if client.send(&json!({"cmd": "session_info"})).is_err() {
                break;
            }
            if !*connected.lock().unwrap() {
                status!("Disconnected.");
                break;
            }
        }
    }

    client.disconnect();
}

/// Interactive delegated mode: `rx` events to stdout, stdin to `send_hex`.
fn run_delegated_interactive(socket_path: &str, echo_enabled: bool, running: &Arc<AtomicBool>) {
    let mut client = StreamingSocketClient::new(socket_path);

    let on_event: EventCb = Box::new(|event| {
        match event.get("event").and_then(|v| v.as_str()) {
            Some("rx") => {}
            Some("dropped") => {
                status!("\r\n{}\r", dropped_text(event));
                return;
            }
            _ => return,
        }
        if let Some(bytes) = decode_rx_event_bytes(event) {
            let _ = io::stdout().write_all(&bytes);
            let _ = io::stdout().flush();
        }
    });
    let on_response: EventCb = Box::new(|response| {
        if response.get("ok").and_then(|v| v.as_bool()) == Some(false) {
            if let Some(err) = response.get("error").and_then(|v| v.as_str()) {
                status!("\r\nError: {}\r\n", err);
            }
        }
    });
    let gone = running.clone();
    let on_disconnect: DisconnectCb = Box::new(move || {
        gone.store(false, Ordering::SeqCst);
    });

    if let Err(e) = client.connect(on_event, on_response, on_disconnect) {
        status!("Error: {}", e);
        std::process::exit(1);
    }
    if let Err(e) = client.subscribe(&["rx"]) {
        status!("Error: {}", e);
        std::process::exit(1);
    }

    if let Err(e) = terminal::enable_raw_mode() {
        status!("Warning: could not enable raw mode: {}", e);
    }

    // Stdin pump. Shares the client's writer through an Arc so the main thread
    // can still unsubscribe on the way out.
    let client_tx = Arc::new(client);
    let stdin_client = client_tx.clone();
    spawn_stdin_pump(running, echo_enabled, move |data| {
        stdin_client
            .send(&json!({"cmd": "send_hex", "data": hex_for_send(data), "typed": true}))
            .map_err(|e| e.to_string())
    });

    while running.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(100));
    }

    let _ = terminal::disable_raw_mode();
    status!("\r\nDisconnected.");
    let _ = client_tx.unsubscribe();
}

/// Open the port in *this* process — the pre-gh #218 behaviour, used when the
/// app isn't running or `--standalone` was passed. `running` is the shared
/// shutdown flag; the signal handler is already installed by `run_direct`.
fn run_direct_standalone(args: &DirectArgs, running: &Arc<AtomicBool>) {
    let config = SerialConfig {
        baud_rate: args.baud,
        data_bits: args.data_bits,
        stop_bits: args.stop_bits.as_u8(),
        parity: args.parity.to_string(),
        flow_control: args.flow_control.to_string(),
    };

    let session = match SerialSession::open(&args.port, &config) {
        Ok(s) => s,
        Err(e) => {
            // A bare "Device or resource busy" leaves the user to guess which
            // process has the port; ask the live sessions and name it (gh #219).
            status!(
                "Error: {}",
                app_lib::discovery::explain_open_failure(
                    &args.port,
                    &e,
                    &std::collections::HashSet::new(),
                )
            );
            std::process::exit(1);
        }
    };

    // Wrap in Arc<Mutex<Option<...>>> so ScriptDeps can share it
    let session_holder: Arc<Mutex<Option<SerialSession>>> = Arc::new(Mutex::new(Some(session)));
    // Read while the device is attached; `--reconnect` uses it to find a device
    // that re-enumerates under a different name (gh #302).
    let port_identity = args
        .reconnect
        .then(|| app_lib::reconnect::current_identity(&args.port))
        .flatten();

    let session_id = uuid::Uuid::new_v4().to_string();
    let socket_path = ipc::session_socket_path(&session_id);

    // Set up hex store and decoder engine (shared state)
    let hex_store = Arc::new(Mutex::new(HexStore::new()));
    let decoder_engine = Arc::new(Mutex::new(DecoderEngine::with_defaults()));
    let receive_buffer = Arc::new(ReceiveBuffer::new());
    let logger = Arc::new(Mutex::new(SessionLogger::new()));
    let rx_observers = Arc::new(RxObservers::new());

    // Whether the device left the terminal in the middle of a line.
    let mid_line = Arc::new(AtomicBool::new(false));

    // Build the RX fan-out callback. A factory rather than a one-off closure so
    // auto-reconnect can attach an identically-wired reader to a reopened port
    // (gh #183).
    let make_reader = {
        let hex_store = hex_store.clone();
        let decoder_engine = decoder_engine.clone();
        let receive_buffer = receive_buffer.clone();
        let logger = logger.clone();
        let rx_observers = rx_observers.clone();
        let is_background = args.background;
        let mid_line = mid_line.clone();
        move || {
            let hex_rx = hex_store.clone();
            let dec_rx = decoder_engine.clone();
            let buf_rx = receive_buffer.clone();
            let log_rx = logger.clone();
            let rx_obs = rx_observers.clone();
            let mid_line = mid_line.clone();
            move |data: &[u8]| {
                // Feed hex store
                hex_rx.lock().unwrap().append_rx(data);

                // Feed decoder engine
                dec_rx.lock().unwrap().process(data, Direction::Rx);

                // Feed receive buffer
                buf_rx.feed(data);

                // Feed the session logger (no-op if not started)
                log_rx.lock().unwrap().log(data);

                // Fan out to any subscribed streaming clients.
                rx_obs.dispatch(data);

                // In foreground mode, print received data to stdout
                if !is_background {
                    mid_line.store(!data.ends_with(b"\n"), Ordering::SeqCst);
                    let _ = io::stdout().write_all(data);
                    let _ = io::stdout().flush();
                }
            }
        }
    };

    // Start the reader on the session (need to borrow from the holder)
    {
        let guard = session_holder.lock().unwrap();
        if let Some(ref session) = *guard {
            session.start_reader(make_reader());
        }
    }

    // What scripts log goes to stderr, because stdout is the device's data
    // (gh #433). Not in the background, unless it is a terminal: the MCP server
    // holds the other end of that pipe without reading it, so a full one would
    // block the script. `bothwire follow --script-log` works for every session.
    let show_log = !args.background || io::stderr().is_terminal();
    let raw = !args.background;
    let event_sink: Arc<app_lib::script_server::EventSink> = Arc::new(move |name, data| {
        if name != "script-log" || !show_log {
            return;
        }
        if raw {
            let before = if mid_line.swap(false, Ordering::SeqCst) {
                "\r\n"
            } else {
                ""
            };
            status!("{before}{}\r", script_log_text(&data, "\r\n"));
        } else {
            status!("{}", script_log_text(&data, "\n"));
        }
    });

    // Start script server for socket access. The breakpoint gate is never used:
    // without the app, a breakpoint is an error.
    let deps = Arc::new(app_lib::script_server::ScriptDeps {
        session: session_holder.clone(),
        hex_store: hex_store.clone(),
        decoder_engine: decoder_engine.clone(),
        receive_buffer: receive_buffer.clone(),
        logger: logger.clone(),
        rx_observers: rx_observers.clone(),
        script_log_observers: Arc::new(RxObservers::new()),
        event_sink,
        breakpoint_gate: Arc::new(app_lib::script_server::BreakpointGate::new()),
        step_gate: Arc::new(app_lib::script_server::StepGate::new()),
        current_run_id: Arc::new(Mutex::new(None)),
        // `shutdown` clears the same flag Ctrl-C does, so a client asking the
        // session to end takes the ordinary exit path — port closed, socket
        // file removed — instead of being signalled by pid (gh #220).
        shutdown: {
            let stop = running.clone();
            Arc::new(move || {
                stop.store(false, Ordering::SeqCst);
                Ok(())
            })
        },
        // A headless `bothwire direct` session: report our own pid so the MCP can
        // adopt and stop it even when it didn't spawn us (gh #172).
        host_pid: Some(std::process::id()),
        activity: Arc::new(app_lib::activity::ActivityLog::new()),
        attached_clients: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
    });
    let mut script_server = ScriptServer::new(&session_id);
    script_server.start(deps);

    // Until the session is told to stop, or the device goes away for good. The
    // two strings go around each message: raw mode needs its own line starts.
    let hold_open = |before: &str, after: &str| {
        while running.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(100));
            let connected = session_holder
                .lock()
                .unwrap()
                .as_ref()
                .map(|s| s.is_connected())
                .unwrap_or(false);
            if connected {
                continue;
            }
            if !args.reconnect {
                status!("{before}Disconnected.{after}");
                break;
            }
            status!("{before}Disconnected. Attempting reconnect...{after}");
            if !reconnect_serial(
                &args.port,
                port_identity.as_ref(),
                &config,
                args.reconnect_timeout,
                running,
                &session_holder,
                &make_reader,
            ) {
                if running.load(Ordering::SeqCst) {
                    status!("{before}Reconnect timed out.{after}");
                }
                break;
            }
            status!("{before}Reconnected.{after}");
        }
    };

    if args.background {
        // Background mode: announce the session, then keep running.
        //
        // Deliberately not `println!`: a supervisor typically reads only the
        // `Session:` line and then stops reading — the MCP's `read_session_id`
        // drops its pipe handle, `bothwire direct … | head -1` closes it — and
        // `println!` *panics* on the resulting EPIPE. That killed a session
        // moments after it announced itself (caught by the gh #177 signal
        // tests). Announcements are best-effort; the socket is the real
        // interface.
        let mut out = io::stdout();
        let _ = writeln!(out, "Session: {}", session_id);
        let _ = writeln!(out, "Socket: {}", socket_path);
        let _ = writeln!(out, "Port: {} @ {} baud", args.port, args.baud);
        let _ = writeln!(out, "Press Ctrl+C to stop.");
        let _ = out.flush();

        hold_open("", "");
    } else {
        // Foreground (interactive) mode
        status!(
            "Connected to {} @ {} baud. Press Ctrl+] to exit.",
            args.port,
            args.baud
        );

        // Enable raw mode for stdin
        if let Err(e) = terminal::enable_raw_mode() {
            status!("Warning: could not enable raw mode: {}", e);
        }

        let session_write = session_holder.clone();
        let hex_tx = hex_store.clone();
        let dec_tx = decoder_engine.clone();
        let answers = receive_buffer.clone();
        let reconnect = args.reconnect;
        spawn_stdin_pump(running, args.echo, move |data| {
            answers.note_typed(data);
            let writer = session_write
                .lock()
                .unwrap()
                .as_ref()
                .map(|s| SessionWriter::Serial(s.writer()));
            let sent = match writer {
                Some(w) => w.write_and_record_tx(&hex_tx, &dec_tx, data),
                None => Err("Session closed".into()),
            };
            // What is typed while the device is away is dropped.
            sent.or_else(|e| if reconnect { Ok(()) } else { Err(e) })
        });

        hold_open("\r\n", "\r");

        running.store(false, Ordering::SeqCst);

        let _ = terminal::disable_raw_mode();
        status!("\r\nClosed.");
    }

    // The port first: `sessions close` takes the end of the socket as the sign
    // that the port is free (gh #410).
    let session = session_holder.lock().unwrap().take();
    if let Some(s) = session {
        s.close();
    }
    script_server.finish();
}

// ── Send ─────────────────────────────────────────────────────────────────────

#[derive(clap::Args)]
struct SendArgs {
    /// Text to send, as UTF-8. Escapes: \r \n \t \0 \\, and \xNN for any one byte
    text: String,

    /// Send as hex bytes (e.g., "48 45 4C 4C 4F")
    #[arg(long)]
    hex: bool,

    /// Send text literally without interpreting escape sequences
    #[arg(long)]
    raw: bool,

    /// Output as JSON
    #[arg(long)]
    json: bool,

    /// Target session ID (default: auto-discover)
    #[arg(long)]
    session: Option<String>,
}

fn run_send(args: &SendArgs) {
    let socket_path = match find_session_socket(args.session.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    };

    let cmd = if args.hex {
        json!({ "cmd": "send_hex", "data": args.text })
    } else if args.raw {
        json!({ "cmd": "send", "data": args.text })
    } else {
        app_lib::escapes::send_command(&args.text)
    };

    match send_socket_command(&socket_path, &cmd) {
        Ok(resp) => {
            if let Some(err) = resp.get("error") {
                if args.json {
                    println!("{}", serde_json::to_string_pretty(&resp).unwrap());
                } else {
                    eprintln!("Error: {}", err);
                }
                std::process::exit(1);
            }
            if args.json {
                println!("{}", serde_json::to_string_pretty(&resp).unwrap());
            }
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    }
}

// ── Hex ──────────────────────────────────────────────────────────────────────

#[derive(clap::Args)]
struct HexArgs {
    #[command(subcommand)]
    action: HexAction,
}

#[derive(Subcommand)]
enum HexAction {
    /// Show hex dump
    Dump(HexDumpArgs),
    /// Clear hex data
    Clear(HexClearArgs),
}

#[derive(clap::Args)]
struct HexDumpArgs {
    /// Output as JSON
    #[arg(long)]
    json: bool,

    /// Stream new hex lines as they arrive (like tail -f)
    #[arg(long)]
    follow: bool,

    /// Target session ID
    #[arg(long)]
    session: Option<String>,
}

#[derive(clap::Args)]
struct HexClearArgs {
    /// Output as JSON
    #[arg(long)]
    json: bool,

    /// Target session ID
    #[arg(long)]
    session: Option<String>,
}

fn run_hex(args: &HexArgs) {
    match &args.action {
        HexAction::Dump(dump_args) => {
            let socket_path = match find_session_socket(dump_args.session.as_deref()) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            };

            let cmd = json!({ "cmd": "hex_dump" });
            match send_socket_command(&socket_path, &cmd) {
                Ok(resp) => {
                    if dump_args.json && !dump_args.follow {
                        println!("{}", serde_json::to_string_pretty(&resp).unwrap());
                    } else if let Some(entries) = resp.get("entries").and_then(|v| v.as_array()) {
                        for entry in entries {
                            let dir = entry
                                .get("direction")
                                .and_then(|v| v.as_str())
                                .unwrap_or("??");
                            let offset = entry.get("offset").and_then(|v| v.as_u64()).unwrap_or(0);
                            let hex = entry.get("hex").and_then(|v| v.as_str()).unwrap_or("");
                            let ascii = entry.get("ascii").and_then(|v| v.as_str()).unwrap_or("");
                            println!("{} {:08X}  {}  {}", dir, offset, hex, ascii);
                        }
                    }
                }
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            }

            if dump_args.follow {
                run_follow_loop(&socket_path, &["hex"], dump_args.json);
            }
        }
        HexAction::Clear(clear_args) => {
            let socket_path = match find_session_socket(clear_args.session.as_deref()) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            };

            let cmd = json!({ "cmd": "hex_clear" });
            match send_socket_command(&socket_path, &cmd) {
                Ok(resp) => {
                    if clear_args.json {
                        println!("{}", serde_json::to_string_pretty(&resp).unwrap());
                    } else {
                        println!("Hex data cleared.");
                    }
                }
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            }
        }
    }
}

// ── Decoders ─────────────────────────────────────────────────────────────────

#[derive(clap::Args)]
struct DecodersArgs {
    #[command(subcommand)]
    action: DecodersAction,
}

#[derive(Subcommand)]
enum DecodersAction {
    /// List available decoders
    List(DecodersListArgs),
    /// Enable a decoder
    Enable(DecoderToggleArgs),
    /// Disable a decoder
    Disable(DecoderToggleArgs),
    /// Show decoded messages
    Messages(DecoderMessagesArgs),
}

#[derive(clap::Args)]
struct DecodersListArgs {
    /// Output as JSON
    #[arg(long)]
    json: bool,

    /// Target session ID
    #[arg(long)]
    session: Option<String>,
}

#[derive(clap::Args)]
struct DecoderToggleArgs {
    /// Decoder ID (e.g., "at-commands", "nmea-0183", "modbus-rtu")
    id: String,

    /// Output as JSON
    #[arg(long)]
    json: bool,

    /// Target session ID
    #[arg(long)]
    session: Option<String>,
}

#[derive(clap::Args)]
struct DecoderMessagesArgs {
    /// Output as JSON
    #[arg(long)]
    json: bool,

    /// Maximum number of messages to show
    #[arg(long)]
    limit: Option<usize>,

    /// Stream new decoded messages as they arrive (like tail -f)
    #[arg(long)]
    follow: bool,

    /// Target session ID
    #[arg(long)]
    session: Option<String>,
}

fn run_decoders(args: &DecodersArgs) {
    match &args.action {
        DecodersAction::List(list_args) => {
            let socket_path = match find_session_socket(list_args.session.as_deref()) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            };

            let cmd = json!({ "cmd": "decoder_list" });
            match send_socket_command(&socket_path, &cmd) {
                Ok(resp) => {
                    if list_args.json {
                        println!("{}", serde_json::to_string_pretty(&resp).unwrap());
                    } else if let Some(decoders) = resp.get("decoders").and_then(|v| v.as_array()) {
                        for d in decoders {
                            let id = d.get("id").and_then(|v| v.as_str()).unwrap_or("?");
                            let name = d.get("name").and_then(|v| v.as_str()).unwrap_or("?");
                            let enabled =
                                d.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
                            let status = if enabled { "[ON]" } else { "[OFF]" };
                            println!("{} {}  {}", status, id, name);
                        }
                    }
                }
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            }
        }
        DecodersAction::Enable(toggle) => {
            let socket_path = match find_session_socket(toggle.session.as_deref()) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            };
            let cmd = json!({ "cmd": "decoder_enable", "id": toggle.id });
            match send_socket_command(&socket_path, &cmd) {
                Ok(resp) => {
                    if let Some(err) = resp.get("error") {
                        if toggle.json {
                            println!("{}", serde_json::to_string_pretty(&resp).unwrap());
                        } else {
                            eprintln!("Error: {}", err);
                        }
                        std::process::exit(1);
                    }
                    if toggle.json {
                        println!("{}", serde_json::to_string_pretty(&resp).unwrap());
                    } else {
                        println!("Decoder '{}' enabled.", toggle.id);
                    }
                }
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            }
        }
        DecodersAction::Disable(toggle) => {
            let socket_path = match find_session_socket(toggle.session.as_deref()) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            };
            let cmd = json!({ "cmd": "decoder_disable", "id": toggle.id });
            match send_socket_command(&socket_path, &cmd) {
                Ok(resp) => {
                    if let Some(err) = resp.get("error") {
                        if toggle.json {
                            println!("{}", serde_json::to_string_pretty(&resp).unwrap());
                        } else {
                            eprintln!("Error: {}", err);
                        }
                        std::process::exit(1);
                    }
                    if toggle.json {
                        println!("{}", serde_json::to_string_pretty(&resp).unwrap());
                    } else {
                        println!("Decoder '{}' disabled.", toggle.id);
                    }
                }
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            }
        }
        DecodersAction::Messages(msg_args) => {
            let socket_path = match find_session_socket(msg_args.session.as_deref()) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            };

            let mut cmd = json!({ "cmd": "decoder_messages" });
            if let Some(limit) = msg_args.limit {
                cmd["limit"] = json!(limit);
            }

            match send_socket_command(&socket_path, &cmd) {
                Ok(resp) => {
                    if msg_args.json && !msg_args.follow {
                        println!("{}", serde_json::to_string_pretty(&resp).unwrap());
                    } else if let Some(messages) = resp.get("messages").and_then(|v| v.as_array()) {
                        for m in messages {
                            let decoder = m.get("decoder").and_then(|v| v.as_str()).unwrap_or("?");
                            let summary = m.get("summary").and_then(|v| v.as_str()).unwrap_or("");
                            let dir = m.get("direction").and_then(|v| v.as_str()).unwrap_or("?");
                            println!("[{}] {} — {}", dir, decoder, summary);
                        }
                        if messages.is_empty() && !msg_args.follow {
                            println!("No decoded messages.");
                        }
                    }
                }
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            }

            if msg_args.follow {
                run_follow_loop(&socket_path, &["decoder"], msg_args.json);
            }
        }
    }
}

// ── Config ───────────────────────────────────────────────────────────────────

#[derive(clap::Args)]
struct ConfigArgs {
    #[command(subcommand)]
    action: Option<ConfigAction>,

    // When no subcommand is provided, fall back to `get` — these flags are
    // available at the top level so `bothwire config --json` works the same
    // as `bothwire config get --json`.
    /// Output as JSON (used when no subcommand is given, equivalent to `get`)
    #[arg(long, global = true)]
    json: bool,

    /// Target session ID (used when no subcommand is given, equivalent to `get`)
    #[arg(long)]
    session: Option<String>,
}

#[derive(Subcommand)]
enum ConfigAction {
    /// Show current serial port configuration
    Get(ConfigGetArgs),
    /// Update serial port configuration
    Update(ConfigUpdateArgs),
}

#[derive(clap::Args)]
struct ConfigGetArgs {
    /// Output as JSON
    #[arg(long)]
    json: bool,

    /// Target session ID
    #[arg(long)]
    session: Option<String>,
}

#[derive(clap::Args)]
struct ConfigUpdateArgs {
    /// Baud rate
    #[arg(long)]
    baud: Option<u32>,

    /// Data bits (5, 6, 7, 8)
    #[arg(long)]
    data_bits: Option<u8>,

    /// Stop bits (1, 1.5, 2)
    #[arg(long)]
    stop_bits: Option<String>,

    /// Parity (None, Odd, Even)
    #[arg(long)]
    parity: Option<String>,

    /// Enable RTS/CTS hardware flow control
    #[arg(long = "rts-cts")]
    rts_cts: bool,

    /// Enable XON/XOFF software flow control
    #[arg(long = "xon-xoff")]
    xon_xoff: bool,

    /// Disable all flow control (overrides --rts-cts / --xon-xoff)
    #[arg(long = "no-flow-control")]
    no_flow_control: bool,

    /// Output as JSON
    #[arg(long)]
    json: bool,

    /// Target session ID
    #[arg(long)]
    session: Option<String>,
}

fn run_config_get(args: &ConfigGetArgs) {
    let socket_path = match find_session_socket(args.session.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    };

    let cmd = json!({ "cmd": "config_get" });
    let resp = match send_socket_command(&socket_path, &cmd) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    };
    if let Some(err) = resp.get("error") {
        eprintln!("Error: {}", err);
        std::process::exit(1);
    }

    if args.json {
        println!("{}", serde_json::to_string_pretty(&resp).unwrap());
        return;
    }

    let config = match resp.get("config") {
        Some(c) => c,
        None => {
            eprintln!("Error: No configuration data");
            std::process::exit(1);
        }
    };

    let baud = config
        .get("baud_rate")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let data_bits = config
        .get("data_bits")
        .and_then(|v| v.as_u64())
        .unwrap_or(8);
    let stop_bits = config
        .get("stop_bits")
        .and_then(|v| v.as_str())
        .unwrap_or("1");
    let parity = config
        .get("parity")
        .and_then(|v| v.as_str())
        .unwrap_or("None");
    let cts = config
        .get("flow_control_cts")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let xon = config
        .get("flow_control_xon")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let parity_short = match parity {
        "None" => "N",
        "Odd" => "O",
        "Even" => "E",
        other => other,
    };

    println!("{} {}{}{}", baud, data_bits, parity_short, stop_bits);

    let mut flow_parts: Vec<&str> = Vec::new();
    if cts {
        flow_parts.push("RTS/CTS");
    }
    if xon {
        flow_parts.push("XON/XOFF");
    }
    if flow_parts.is_empty() {
        flow_parts.push("None");
    }
    println!("Flow control: {}", flow_parts.join(" + "));
}

fn run_config_update(args: &ConfigUpdateArgs) {
    let socket_path = match find_session_socket(args.session.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    };

    let mut cmd = serde_json::Map::new();
    cmd.insert("cmd".into(), json!("config_update"));

    if let Some(b) = args.baud {
        cmd.insert("baud_rate".into(), json!(b));
    }
    if let Some(db) = args.data_bits {
        cmd.insert("data_bits".into(), json!(db));
    }
    if let Some(ref sb) = args.stop_bits {
        cmd.insert("stop_bits".into(), json!(sb));
    }
    if let Some(ref p) = args.parity {
        cmd.insert("parity".into(), json!(p));
    }

    if args.no_flow_control {
        cmd.insert("flow_control_cts".into(), json!(false));
        cmd.insert("flow_control_xon".into(), json!(false));
    } else {
        if args.rts_cts {
            cmd.insert("flow_control_cts".into(), json!(true));
        }
        if args.xon_xoff {
            cmd.insert("flow_control_xon".into(), json!(true));
        }
    }

    let cmd_val = serde_json::Value::Object(cmd);
    let resp = match send_socket_command(&socket_path, &cmd_val) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    };
    if let Some(err) = resp.get("error") {
        eprintln!("Error: {}", err);
        std::process::exit(1);
    }

    if args.json {
        println!("{}", serde_json::to_string_pretty(&resp).unwrap());
    } else {
        println!("Configuration updated.");
    }
}

fn run_config(args: &ConfigArgs) {
    match &args.action {
        Some(ConfigAction::Get(get_args)) => run_config_get(get_args),
        Some(ConfigAction::Update(update_args)) => run_config_update(update_args),
        None => {
            // Swift defaultSubcommand: Get — surface the top-level flags
            let get_args = ConfigGetArgs {
                json: args.json,
                session: args.session.clone(),
            };
            run_config_get(&get_args);
        }
    }
}

// ── Settings ─────────────────────────────────────────────────────────────────

#[derive(clap::Args)]
struct SettingsArgs {
    #[command(subcommand)]
    action: SettingsAction,

    /// Output as JSON
    #[arg(long, global = true)]
    json: bool,
}

#[derive(Subcommand)]
enum SettingsAction {
    /// Show current settings
    Show,
    /// Set a setting value
    Set(SettingsSetArgs),
    /// Reset all settings to defaults
    Reset,
    /// Show config file path
    Path,
}

#[derive(clap::Args)]
struct SettingsSetArgs {
    /// default_baud, default_data_bits, default_stop_bits, default_parity,
    /// default_flow_control or json_output
    key: String,
    /// What the option accepts, such as 9600 or even; true or false for json_output
    value: String,
}

fn run_settings(args: &SettingsArgs, mut config: CliConfig, file: &ConfigFile) {
    match &args.action {
        SettingsAction::Show => {
            // Show always emits JSON (CliConfig is Serialize) — `--json` is a
            // no-op here, kept for symmetry with other commands.
            let json = serde_json::to_string_pretty(&config).unwrap();
            println!("{}", json);
        }
        SettingsAction::Set(set_args) => {
            if !SETTINGS.contains(&set_args.key.as_str()) {
                if args.json {
                    let out = json!({
                        "ok": false,
                        "error": format!("Unknown setting: {}", set_args.key),
                        "valid_keys": SETTINGS,
                    });
                    println!("{}", serde_json::to_string_pretty(&out).unwrap());
                } else {
                    eprintln!("Unknown setting: {}", set_args.key);
                    eprintln!("Valid keys: {}", SETTINGS.join(", "));
                }
                std::process::exit(1);
            }
            if let Err(e) = check_setting(&set_args.key, &set_args.value) {
                if args.json {
                    let out = json!({ "ok": false, "error": e });
                    println!("{}", serde_json::to_string_pretty(&out).unwrap());
                } else {
                    eprintln!("Error: {}", e);
                }
                std::process::exit(1);
            }
            config.put(&set_args.key, Some(&set_args.value));
            match file.write(&config) {
                Ok(()) => {
                    if args.json {
                        let out = json!({
                            "ok": true,
                            "key": set_args.key,
                            "value": set_args.value,
                        });
                        println!("{}", serde_json::to_string_pretty(&out).unwrap());
                    } else {
                        println!("Set {} = {}", set_args.key, set_args.value);
                    }
                }
                Err(e) => {
                    if args.json {
                        let out = json!({ "ok": false, "error": e });
                        println!("{}", serde_json::to_string_pretty(&out).unwrap());
                    } else {
                        eprintln!("Error saving config: {}", e);
                    }
                    std::process::exit(1);
                }
            }
        }
        SettingsAction::Reset => match file.write(&CliConfig::default()) {
            Ok(()) => {
                if args.json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&json!({"ok": true})).unwrap()
                    );
                } else {
                    println!("Settings reset to defaults.");
                }
            }
            Err(e) => {
                if args.json {
                    let out = json!({ "ok": false, "error": e });
                    println!("{}", serde_json::to_string_pretty(&out).unwrap());
                } else {
                    eprintln!("Error saving config: {}", e);
                }
                std::process::exit(1);
            }
        },
        SettingsAction::Path => {
            let path = CliConfig::config_path().display().to_string();
            if args.json {
                let out = json!({ "ok": true, "path": path });
                println!("{}", serde_json::to_string_pretty(&out).unwrap());
            } else {
                println!("{}", path);
            }
        }
    }
}

// ── Info ──────────────────────────────────────────────────────────────────────

#[derive(clap::Args)]
struct InfoArgs {
    /// Output as JSON
    #[arg(long)]
    json: bool,

    /// Target session ID
    #[arg(long)]
    session: Option<String>,
}

fn run_info(args: &InfoArgs) {
    let socket_path = match find_session_socket(args.session.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    };

    // Extract session ID from socket path (bothwire-{id}.sock)
    let session_id = socket_path
        .rsplit('/')
        .next()
        .unwrap_or("")
        .strip_prefix("bothwire-")
        .and_then(|s| s.strip_suffix(".sock"))
        .unwrap_or("?");

    let cmd = json!({ "cmd": "session_info" });
    match send_socket_command(&socket_path, &cmd) {
        Ok(resp) => {
            if args.json {
                println!("{}", serde_json::to_string_pretty(&resp).unwrap());
            } else {
                let port = resp.get("port").and_then(|v| v.as_str()).unwrap_or("?");
                let connected = resp
                    .get("connected")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let tx = resp.get("bytes_sent").and_then(|v| v.as_u64()).unwrap_or(0);
                let rx = resp
                    .get("bytes_received")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);

                println!("Session:    {}", session_id);
                println!("Port:       {}", port);
                println!("Connected:  {}", if connected { "yes" } else { "no" });
                println!("TX bytes:   {}", tx);
                println!("RX bytes:   {}", rx);
            }
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    }
}

// ── Status ───────────────────────────────────────────────────────────────────

#[derive(clap::Args)]
struct StatusArgs {
    /// Output as JSON
    #[arg(long)]
    json: bool,
}

fn run_status(args: &StatusArgs) {
    // Discover all active session sockets
    let mut sessions: Vec<(String, serde_json::Value)> = Vec::new();

    for session_id in ipc::list_session_ids() {
        let sock_path = ipc::session_socket_path(&session_id);
        let cmd = json!({ "cmd": "session_info" });
        if let Ok(resp) = send_socket_command(&sock_path, &cmd) {
            sessions.push((session_id, resp));
        }
    }

    if args.json {
        let json_list: Vec<&serde_json::Value> = sessions.iter().map(|(_, v)| v).collect();
        println!("{}", serde_json::to_string_pretty(&json_list).unwrap());
    } else if sessions.is_empty() {
        println!("No active sessions.");
    } else {
        println!("{} active session(s):", sessions.len());
        for (id, s) in &sessions {
            let port = s.get("port").and_then(|v| v.as_str()).unwrap_or("?");
            let connected = s
                .get("connected")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let status_str = if connected {
                "connected"
            } else {
                "disconnected"
            };
            println!("  {} — {} ({})", id, port, status_str);
        }
    }
}

// ── Router ───────────────────────────────────────────────────────────────────

#[derive(clap::Args)]
struct RouterArgs {
    #[command(subcommand)]
    action: RouterAction,

    /// Output as JSON (applies to stop/pause/resume/emergency-stop/clear;
    /// start/status/traffic have their own --json flags for historical reasons)
    #[arg(long, global = true)]
    json: bool,
}

#[derive(Subcommand)]
enum RouterAction {
    /// Start the router bridge between two serial ports
    Start(RouterStartArgs),
    /// Stop the app's router and close its ports
    Stop,
    /// Pause the app's router (ports stay open, data that arrives is dropped)
    Pause,
    /// Resume the app's router
    Resume,
    /// Emergency stop — immediately halt all forwarding of the app's router
    EmergencyStop,
    /// Show the status of the app's router
    Status(RouterStatusArgs),
    /// Show the traffic log of the app's router
    Traffic(RouterTrafficArgs),
    /// Clear the traffic log of the app's router
    Clear,
}

#[derive(clap::Args)]
struct RouterStartArgs {
    /// Port A path (e.g., /dev/ttyUSB0)
    port_a: String,

    /// Port B path (e.g., /dev/ttyUSB1)
    port_b: String,

    /// Baud rate for port A
    #[arg(long, default_value_t = 115200)]
    baud_a: u32,

    /// Baud rate for port B
    #[arg(long, default_value_t = 115200)]
    baud_b: u32,

    /// Data bits for both ports (5-8)
    #[arg(long, default_value_t = 8)]
    data_bits: u8,

    /// Stop bits for both ports
    #[arg(long, value_enum, default_value_t = StopBitsOption::One)]
    stop_bits: StopBitsOption,

    /// Parity for both ports
    #[arg(long, value_enum, default_value_t = ParityOption::None)]
    parity: ParityOption,

    /// Flow control for both ports
    #[arg(long, value_enum, default_value_t = FlowControlOption::None)]
    flow_control: FlowControlOption,

    /// Output as JSON
    #[arg(long)]
    json: bool,

    /// Follow traffic log after starting (like tail -f)
    #[arg(long)]
    follow: bool,
}

#[derive(clap::Args)]
struct RouterStatusArgs {
    /// Output as JSON
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, ValueEnum)]
enum TrafficDirection {
    #[value(name = "a2b")]
    AToB,
    #[value(name = "b2a")]
    BToA,
}

impl TrafficDirection {
    /// The `direction` of a traffic entry.
    fn label(self) -> &'static str {
        match self {
            TrafficDirection::AToB => "A\u{2192}B",
            TrafficDirection::BToA => "B\u{2192}A",
        }
    }
}

#[derive(clap::Args)]
struct RouterTrafficArgs {
    /// Output as JSON (with --follow, one object per line)
    #[arg(long)]
    json: bool,

    /// Maximum number of entries to show (with --follow, end after them)
    #[arg(long)]
    limit: Option<usize>,

    /// Show one direction only
    #[arg(long, value_enum, ignore_case = true)]
    direction: Option<TrafficDirection>,

    /// Keep printing new entries until Ctrl+C (like tail -f)
    #[arg(long)]
    follow: bool,
}

/// Send a command to the router of the app and return its answer. Without the app, or
/// when the answer is an error, say so and exit with code 1.
fn ask_router(cmd: &serde_json::Value, json: bool, follow: bool) -> serde_json::Value {
    let path = app_socket_path();
    let error = match send_socket_command(&path, cmd) {
        Ok(resp) if resp["ok"] == true => return resp,
        Ok(resp) => resp["error"]
            .as_str()
            .unwrap_or("Unknown error")
            .to_string(),
        Err(e) => match LocalStream::connect(&path) {
            Err(c) if ipc::error_means_not_running(c.kind()) && follow => {
                "The Bothwire app is not running.".to_string()
            }
            Err(c) if ipc::error_means_not_running(c.kind()) => {
                "The Bothwire app is not running. This command is for the router in the app. \
                 To end a router started with 'bothwire router start', press Ctrl+C where it runs."
                    .to_string()
            }
            _ => e,
        },
    };
    if json {
        let out = json!({ "ok": false, "error": error });
        if follow {
            println!("{}", out);
        } else {
            println!("{}", serde_json::to_string_pretty(&out).unwrap());
        }
    } else {
        eprintln!("Error: {}", error);
    }
    std::process::exit(1);
}

/// A router command whose answer says no more than that it worked.
fn control_router(cmd: &str, json: bool, success_msg: &str) {
    let resp = ask_router(&json!({ "cmd": cmd }), json, false);
    if json {
        println!("{}", serde_json::to_string_pretty(&resp).unwrap());
    } else {
        println!("{}", success_msg);
    }
}

/// Reduce a `router_traffic` answer to one direction, and then to `limit` entries.
fn select_traffic(
    resp: &mut serde_json::Value,
    direction: Option<TrafficDirection>,
    limit: Option<usize>,
) {
    let mut entries = resp["entries"].as_array().cloned().unwrap_or_default();
    if let Some(direction) = direction {
        entries.retain(|e| e["direction"] == direction.label());
    }
    if let Some(limit) = limit.filter(|l| *l < entries.len()) {
        resp["next_index"] = entries[limit]["index"].clone();
        resp["truncated"] = json!(true);
        entries.truncate(limit);
    }
    resp["count"] = json!(entries.len());
    resp["entries"] = json!(entries);
}

/// Print the entries of a `router_traffic` answer, and return how many there were.
fn print_traffic(resp: &serde_json::Value, json: bool) -> usize {
    let entries = resp["entries"].as_array().map_or(&[][..], |e| e);
    for entry in entries {
        print_event(&json!({ "event": "traffic", "data": entry }), json);
    }
    entries.len()
}

fn follow_router_traffic(args: &RouterTrafficArgs) {
    // Not a flag for the loop: that would wait for an app that is busy.
    ctrlc::set_handler(|| std::process::exit(0)).expect("Error setting Ctrl-C handler");

    if !args.json {
        eprintln!("Streaming traffic... Press Ctrl+C to stop.");
    }

    let mut since = 0;
    let mut left = args.limit;
    loop {
        let cmd = json!({ "cmd": "router_traffic", "since": since });
        let mut resp = ask_router(&cmd, args.json, true);
        // Clearing the log does not reset the numbers, but another app starts at 0.
        if resp["next_index"].as_u64().is_some_and(|next| next < since) {
            since = 0;
            continue;
        }
        // Not `next_index`: an entry added while the app answers can be counted there
        // and be missing from `entries`.
        let last = resp["entries"].as_array().and_then(|e| e.last());
        if let Some(index) = last.and_then(|e| e["index"].as_u64()) {
            since = index + 1;
        }
        select_traffic(&mut resp, args.direction, left);
        let shown = print_traffic(&resp, args.json);
        left = left.map(|l| l - shown);
        if left == Some(0) {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn run_router(args: &RouterArgs) {
    match &args.action {
        RouterAction::Start(start_args) => {
            use app_lib::router::{RouterConfig, RouterEngine};
            use app_lib::serial::SerialConfig;

            let config = RouterConfig {
                port_a: start_args.port_a.clone(),
                port_b: start_args.port_b.clone(),
                config_a: SerialConfig {
                    baud_rate: start_args.baud_a,
                    data_bits: start_args.data_bits,
                    stop_bits: start_args.stop_bits.as_u8(),
                    parity: start_args.parity.to_string(),
                    flow_control: start_args.flow_control.to_string(),
                },
                config_b: SerialConfig {
                    baud_rate: start_args.baud_b,
                    data_bits: start_args.data_bits,
                    stop_bits: start_args.stop_bits.as_u8(),
                    parity: start_args.parity.to_string(),
                    flow_control: start_args.flow_control.to_string(),
                },
                auto_start: true,
            };

            let engine = RouterEngine::new();
            if let Err(e) = engine.start(config) {
                eprintln!("Error: {}", e);
                std::process::exit(1);
            }

            if start_args.json {
                let status = engine.status();
                println!("{}", serde_json::to_string_pretty(&status).unwrap());
            } else {
                eprintln!(
                    "Router started: {} <-> {} (baud {}/{}). Press Ctrl+C to stop.",
                    start_args.port_a, start_args.port_b, start_args.baud_a, start_args.baud_b
                );
            }

            // Keep running until Ctrl+C
            let running = Arc::new(AtomicBool::new(true));
            let r = running.clone();
            ctrlc::set_handler(move || {
                r.store(false, Ordering::SeqCst);
            })
            .expect("Error setting Ctrl-C handler");

            let mut last_index: u64 = 0;
            while running.load(Ordering::SeqCst) {
                if start_args.follow {
                    let entries = engine.traffic_since(last_index);
                    for entry in &entries {
                        let ts = entry.timestamp;
                        let secs = ts as u64 % 86400;
                        let h = secs / 3600;
                        let m = (secs % 3600) / 60;
                        let s = secs % 60;
                        let ms = ((ts - ts.floor()) * 1000.0) as u64;
                        println!(
                            "{:02}:{:02}:{:02}.{:03} {} {}  {}",
                            h,
                            m,
                            s,
                            ms,
                            entry.direction,
                            entry.hex_string(),
                            entry.ascii_string()
                        );
                    }
                    if let Some(last) = entries.last() {
                        last_index = last.index + 1;
                    }
                }

                // Check for error state
                let status = engine.status();
                if let app_lib::router::RouterState::Error(ref msg) = status.state {
                    eprintln!("Router error: {}", msg);
                    break;
                }

                std::thread::sleep(Duration::from_millis(250));
            }

            engine.stop();
            let status = engine.status();
            if !start_args.json {
                eprintln!(
                    "\nRouter stopped. A\u{2192}B: {} bytes, B\u{2192}A: {} bytes, {} entries",
                    status.bytes_a_to_b, status.bytes_b_to_a, status.entry_count
                );
            }
        }
        RouterAction::Stop => control_router("router_stop", args.json, "Router stopped."),
        RouterAction::Pause => control_router("router_pause", args.json, "Router paused."),
        RouterAction::Resume => control_router("router_resume", args.json, "Router resumed."),
        RouterAction::EmergencyStop => {
            control_router("router_emergency_stop", args.json, "Router stopped.")
        }
        RouterAction::Status(status_args) => {
            let resp = ask_router(&json!({ "cmd": "router_status" }), status_args.json, false);
            if status_args.json {
                println!("{}", serde_json::to_string_pretty(&resp).unwrap());
                return;
            }
            let status = &resp["status"];
            let text = |v: &serde_json::Value| v.as_str().unwrap_or("?").to_string();
            let number = |v: &serde_json::Value| v.as_u64().unwrap_or(0);

            let mut state = text(&status["state"]["state"]);
            if let Some(message) = status["state"]["message"].as_str() {
                state = format!("{}: {}", state, message);
            }
            println!("State:      {}", state);
            println!("Port A:     {}", text(&status["port_a"]));
            println!("Port B:     {}", text(&status["port_b"]));
            println!(
                "A\u{2192}B:       {} bytes",
                number(&status["bytes_a_to_b"])
            );
            println!(
                "B\u{2192}A:       {} bytes",
                number(&status["bytes_b_to_a"])
            );
            println!("Entries:    {}", number(&status["entry_count"]));
        }
        RouterAction::Traffic(traffic_args) => {
            if traffic_args.follow {
                follow_router_traffic(traffic_args);
                return;
            }
            let cmd = json!({ "cmd": "router_traffic" });
            let mut resp = ask_router(&cmd, traffic_args.json, false);
            select_traffic(&mut resp, traffic_args.direction, traffic_args.limit);
            if traffic_args.json {
                println!("{}", serde_json::to_string_pretty(&resp).unwrap());
            } else if print_traffic(&resp, false) == 0 {
                println!("No traffic entries.");
            }
        }
        RouterAction::Clear => control_router("router_clear", args.json, "Traffic log cleared."),
    }
}

// ── Buffer ───────────────────────────────────────────────────────────────────

#[derive(clap::Args)]
struct BufferArgs {
    /// Clear the buffer after dumping
    #[arg(long)]
    clear: bool,

    /// Output as JSON
    #[arg(long)]
    json: bool,

    /// Target session ID
    #[arg(long)]
    session: Option<String>,
}

fn run_buffer(args: &BufferArgs) {
    let socket_path = match find_session_socket(args.session.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    };

    let cmd = json!({ "cmd": "get_buffer", "clear": args.clear });
    match send_socket_command(&socket_path, &cmd) {
        Ok(resp) => {
            if let Some(err) = resp.get("error") {
                eprintln!("Error: {}", err);
                std::process::exit(1);
            }
            if args.json {
                println!("{}", serde_json::to_string_pretty(&resp).unwrap());
            } else if let Some(buffer) = resp.get("buffer").and_then(|v| v.as_str()) {
                if !buffer.is_empty() {
                    print!("{}", buffer);
                    let _ = io::stdout().flush();
                }
            }
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    }
}

// ── Break ────────────────────────────────────────────────────────────────────

#[derive(clap::Args)]
struct BreakArgs {
    /// Output as JSON
    #[arg(long)]
    json: bool,

    /// Target session ID
    #[arg(long)]
    session: Option<String>,
}

fn run_break(args: &BreakArgs) {
    let socket_path = match find_session_socket(args.session.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    };

    let cmd = json!({ "cmd": "send_break" });
    match send_socket_command(&socket_path, &cmd) {
        Ok(resp) => {
            if let Some(err) = resp.get("error") {
                eprintln!("Error: {}", err);
                std::process::exit(1);
            }
            if args.json {
                println!("{}", serde_json::to_string_pretty(&resp).unwrap());
            } else {
                println!("Break sent.");
            }
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    }
}

// ── Modem ────────────────────────────────────────────────────────────────────

#[derive(clap::Args)]
struct ModemArgs {
    #[command(subcommand)]
    action: Option<ModemAction>,

    /// Output as JSON (applies to default `status` subcommand)
    #[arg(long, global = true)]
    json: bool,

    /// Target session ID
    #[arg(long, global = true)]
    session: Option<String>,
}

#[derive(Subcommand)]
enum ModemAction {
    /// Show modem signal status (default)
    Status,
    /// Set DTR signal (on|off)
    Dtr(ModemSetArgs),
    /// Set RTS signal (on|off)
    Rts(ModemSetArgs),
}

#[derive(clap::Args)]
struct ModemSetArgs {
    /// on or off
    state: String,
}

fn parse_modem_state(state: &str) -> Result<bool, String> {
    match state.to_ascii_lowercase().as_str() {
        "on" | "1" | "true" | "high" => Ok(true),
        "off" | "0" | "false" | "low" => Ok(false),
        _ => Err(format!("Invalid state '{}'. Use 'on' or 'off'.", state)),
    }
}

fn run_modem(args: &ModemArgs) {
    let socket_path = match find_session_socket(args.session.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    };

    // Default subcommand is Status
    let action = args.action.as_ref().unwrap_or(&ModemAction::Status);

    match action {
        ModemAction::Status => {
            let cmd = json!({ "cmd": "modem_status" });
            match send_socket_command(&socket_path, &cmd) {
                Ok(resp) => {
                    if let Some(err) = resp.get("error") {
                        eprintln!("Error: {}", err);
                        std::process::exit(1);
                    }
                    if args.json {
                        println!("{}", serde_json::to_string_pretty(&resp).unwrap());
                    } else {
                        let fmt = |k: &str| -> &'static str {
                            if resp.get(k).and_then(|v| v.as_bool()).unwrap_or(false) {
                                "ON "
                            } else {
                                "OFF"
                            }
                        };
                        println!(
                            "CTS: {}  DSR: {}  DCD: {}  RI: {}",
                            fmt("cts"),
                            fmt("dsr"),
                            fmt("dcd"),
                            fmt("ri")
                        );
                    }
                }
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            }
        }
        ModemAction::Dtr(set_args) => {
            let enabled = match parse_modem_state(&set_args.state) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            };
            let cmd = json!({ "cmd": "set_dtr", "enabled": enabled });
            match send_socket_command(&socket_path, &cmd) {
                Ok(resp) => {
                    if let Some(err) = resp.get("error") {
                        eprintln!("Error: {}", err);
                        std::process::exit(1);
                    }
                    if args.json {
                        println!("{}", serde_json::to_string_pretty(&resp).unwrap());
                    } else {
                        println!("DTR {}", if enabled { "ON" } else { "OFF" });
                    }
                }
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            }
        }
        ModemAction::Rts(set_args) => {
            let enabled = match parse_modem_state(&set_args.state) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            };
            let cmd = json!({ "cmd": "set_rts", "enabled": enabled });
            match send_socket_command(&socket_path, &cmd) {
                Ok(resp) => {
                    if let Some(err) = resp.get("error") {
                        eprintln!("Error: {}", err);
                        std::process::exit(1);
                    }
                    if args.json {
                        println!("{}", serde_json::to_string_pretty(&resp).unwrap());
                    } else {
                        println!("RTS {}", if enabled { "ON" } else { "OFF" });
                    }
                }
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            }
        }
    }
}

// ── Receive ──────────────────────────────────────────────────────────────────

#[derive(clap::Args)]
struct ReceiveArgs {
    /// Wait for this text in what arrived since the last send
    ///
    /// The last send of any client counts: this command, the app, an agent or a
    /// script. An answer that arrived before the wait started is found too. If
    /// nothing was sent yet, all received data is searched.
    #[arg(long)]
    wait_for: Option<String>,

    /// Wait for a match of this regular expression, in the same data
    ///
    /// `^` is the start of all received data. Use `(?m)^` for the start of a line.
    #[arg(long)]
    wait_for_regex: Option<String>,

    /// Also find what arrived before the last send
    #[arg(long)]
    whole_buffer: bool,

    /// Timeout in seconds (default: 10)
    #[arg(long, default_value_t = 10.0)]
    timeout: f64,

    /// Stream raw received data continuously (like tail -f)
    #[arg(long)]
    follow: bool,

    /// Output as JSON
    #[arg(long)]
    json: bool,

    /// Target session ID
    #[arg(long)]
    session: Option<String>,
}

fn run_receive(args: &ReceiveArgs) {
    // --follow mode (only when no --wait-for/--wait-for-regex pattern)
    if args.follow && args.wait_for.is_none() && args.wait_for_regex.is_none() {
        let socket_path = match find_session_socket(args.session.as_deref()) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("Error: {}", e);
                std::process::exit(1);
            }
        };
        run_follow_loop(&socket_path, &["rx"], args.json);
        return;
    }

    let socket_path = match find_session_socket(args.session.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    };

    let wait = |cmd: &str, pattern: &str| {
        json!({
            "cmd": cmd, "pattern": pattern, "timeout": args.timeout,
            "since_send": !args.whole_buffer,
        })
    };
    let cmd = if let Some(pattern) = &args.wait_for {
        wait("wait_for", pattern)
    } else if let Some(pattern) = &args.wait_for_regex {
        wait("wait_for_regex", pattern)
    } else {
        // Default: dump current buffer
        json!({ "cmd": "get_buffer", "clear": false })
    };

    let deadline = if args.wait_for.is_some() || args.wait_for_regex.is_some() {
        wait_deadline(args.timeout)
    } else {
        SOCKET_REQUEST_TIMEOUT
    };
    let resp = match send_socket_command_within(&socket_path, &cmd, deadline) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    };

    if args.json {
        println!("{}", serde_json::to_string_pretty(&resp).unwrap());
        if resp.get("ok").and_then(|v| v.as_bool()) != Some(true) {
            std::process::exit(1);
        }
        return;
    }

    if resp.get("ok").and_then(|v| v.as_bool()) == Some(true) {
        if let Some(m) = resp.get("match").and_then(|v| v.as_str()) {
            println!("{}", m);
        } else if let Some(buffer) = resp.get("buffer").and_then(|v| v.as_str()) {
            if !buffer.is_empty() {
                println!("{}", buffer);
            }
        }
    } else {
        let error = resp
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("Unknown error");
        if error == "timeout" {
            if let Some(buffer) = resp.get("buffer").and_then(|v| v.as_str()) {
                if !buffer.is_empty() {
                    eprintln!("Timeout. Buffer so far:");
                    println!("{}", buffer);
                } else {
                    eprintln!("Timeout. No data received.");
                }
            } else {
                eprintln!("Timeout. No data received.");
            }
        } else {
            eprintln!("Error: {}", error);
        }
        std::process::exit(1);
    }
}

// ── Log ──────────────────────────────────────────────────────────────────────

#[derive(clap::Args)]
struct LogArgs {
    #[command(subcommand)]
    action: LogAction,
}

#[derive(Subcommand)]
enum LogAction {
    /// Start logging session data to a file
    Start(LogStartArgs),
    /// Stop logging
    Stop(LogStopArgs),
}

#[derive(clap::Args)]
struct LogStartArgs {
    /// File path to write the log to
    path: String,

    /// Use timestamped format (default: raw)
    #[arg(long)]
    timestamped: bool,

    /// Output as JSON
    #[arg(long)]
    json: bool,

    /// Target session ID
    #[arg(long)]
    session: Option<String>,
}

#[derive(clap::Args)]
struct LogStopArgs {
    /// Output as JSON
    #[arg(long)]
    json: bool,

    /// Target session ID
    #[arg(long)]
    session: Option<String>,
}

fn run_log(args: &LogArgs) {
    match &args.action {
        LogAction::Start(start_args) => {
            let socket_path = match find_session_socket(start_args.session.as_deref()) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            };

            // Resolve relative paths against the current working directory so
            // the session (which may have a different cwd) writes where the
            // user expects.
            let resolved_path = if start_args.path.starts_with('/') {
                start_args.path.clone()
            } else {
                match std::env::current_dir() {
                    Ok(cwd) => cwd.join(&start_args.path).to_string_lossy().to_string(),
                    Err(e) => {
                        eprintln!("Error: could not get current directory: {}", e);
                        std::process::exit(1);
                    }
                }
            };

            let mut cmd = json!({
                "cmd": "log_start",
                "path": resolved_path,
            });
            if start_args.timestamped {
                cmd["timestamped"] = json!(true);
            }

            match send_socket_command(&socket_path, &cmd) {
                Ok(resp) => {
                    if let Some(err) = resp.get("error") {
                        eprintln!("Error: {}", err);
                        std::process::exit(1);
                    }
                    if start_args.json {
                        println!("{}", serde_json::to_string_pretty(&resp).unwrap());
                    } else {
                        println!("Logging started: {}", resolved_path);
                    }
                }
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            }
        }
        LogAction::Stop(stop_args) => {
            let socket_path = match find_session_socket(stop_args.session.as_deref()) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            };

            let cmd = json!({ "cmd": "log_stop" });
            match send_socket_command(&socket_path, &cmd) {
                Ok(resp) => {
                    if let Some(err) = resp.get("error") {
                        eprintln!("Error: {}", err);
                        std::process::exit(1);
                    }
                    if stop_args.json {
                        println!("{}", serde_json::to_string_pretty(&resp).unwrap());
                    } else {
                        println!("Logging stopped.");
                    }
                }
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            }
        }
    }
}

// ── Sessions ─────────────────────────────────────────────────────────────────

#[derive(clap::Args)]
struct SessionsArgs {
    #[command(subcommand)]
    action: Option<SessionsAction>,

    /// Output as JSON (used when no subcommand is given — same as `list`)
    #[arg(long, global = true)]
    json: bool,
}

#[derive(Subcommand)]
enum SessionsAction {
    /// List active sessions (default): the app's, or the background sessions
    /// if the app is not running
    List,
    /// Create a new session (serial or shell). Requires the GUI app running
    /// at `/tmp/bothwire-app.sock`. The new session appears in the sidebar
    /// immediately; the window keeps showing the session it was on. With
    /// `--json` the answer has a `session_id`: pass it as `--session` to use
    /// the new session.
    Create(SessionsCreateArgs),
    /// Close a session, given its port or id. A background session (`bothwire
    /// direct`) needs no app: it is asked to stop, and the command returns once
    /// its port is free. A session of the app is closed by the app.
    Close(SessionsCloseArgs),
    /// Make a session the default for commands given no `--session`. The
    /// window keeps showing the session it was on.
    Select(SessionsSelectArgs),
}

#[derive(clap::Args)]
struct SessionsCreateArgs {
    /// Session type
    #[arg(long, default_value = "serial")]
    kind: String,

    /// Serial port path (required when --kind=serial)
    #[arg(long)]
    port: Option<String>,

    /// Baud rate (serial)
    #[arg(long, default_value_t = 115200)]
    baud: u32,

    /// Data bits (serial)
    #[arg(long, default_value_t = 8)]
    data_bits: u8,

    /// Stop bits (serial)
    #[arg(long, value_enum, default_value_t = StopBitsOption::One)]
    stop_bits: StopBitsOption,

    /// Parity (serial)
    #[arg(long, value_enum, default_value_t = ParityOption::None)]
    parity: ParityOption,

    /// Flow control (serial) — `none`, `hardware` (RTS/CTS), `software` (XON/XOFF).
    #[arg(long, default_value = "none")]
    flow_control: String,
}

#[derive(clap::Args)]
struct SessionsCloseArgs {
    /// Port (e.g., /dev/ttyUSB0) or session ID
    #[arg(value_name = "PORT_OR_ID")]
    session: String,
}

#[derive(clap::Args)]
struct SessionsSelectArgs {
    /// Session ID to select
    session_id: String,
}

fn run_sessions(args: &SessionsArgs) {
    let action = args.action.as_ref().unwrap_or(&SessionsAction::List);

    match action {
        SessionsAction::List => run_sessions_list(args.json),
        SessionsAction::Create(c) => run_sessions_create(c, args.json),
        SessionsAction::Close(c) => run_sessions_close(c, args.json),
        SessionsAction::Select(s) => run_sessions_select(s, args.json),
    }
}

/// Send a command to the app socket and render its response in the
/// CLI-standard (`ok`/`error` + pretty JSON when --json) format. Exits
/// with code 1 on failure.
fn app_socket_write_op(cmd: serde_json::Value, json: bool, success_msg: &str) {
    if !app_socket_available() {
        let msg = format!(
            "Bothwire GUI app is not running (socket {} missing)",
            ipc::app_socket_path()
        );
        if json {
            let out = json!({ "ok": false, "error": msg });
            println!("{}", serde_json::to_string_pretty(&out).unwrap());
        } else {
            eprintln!("{}", msg);
        }
        std::process::exit(1);
    }
    match send_app_command(&cmd) {
        Ok(resp) => {
            if json {
                println!("{}", serde_json::to_string_pretty(&resp).unwrap());
            } else if resp.get("ok").and_then(|v| v.as_bool()) == Some(true) {
                println!("{}", success_msg);
            } else {
                let err = resp
                    .get("error")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Unknown error");
                eprintln!("Error: {}", err);
                std::process::exit(1);
            }
            if resp.get("ok").and_then(|v| v.as_bool()) != Some(true) {
                std::process::exit(1);
            }
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    }
}

fn run_sessions_create(args: &SessionsCreateArgs, json: bool) {
    let mut cmd = json!({
        "cmd": "create_session",
        "type": args.kind,
    });
    match args.kind.as_str() {
        "serial" => {
            let port = match &args.port {
                Some(p) if !p.is_empty() => p,
                _ => {
                    let msg = "--port is required for --kind=serial";
                    if json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&json!({
                                "ok": false, "error": msg,
                            }))
                            .unwrap()
                        );
                    } else {
                        eprintln!("{}", msg);
                    }
                    std::process::exit(1);
                }
            };
            cmd["port"] = json!(port);
            cmd["baud"] = json!(args.baud);
            cmd["data_bits"] = json!(args.data_bits);
            cmd["stop_bits"] = json!(args.stop_bits.as_u8());
            cmd["parity"] = json!(args.parity.to_string());
            cmd["flow_control"] = json!(args.flow_control);
        }
        "shell" => { /* no extra fields */ }
        _ => {
            let msg = format!(
                "--kind={:?}: only 'serial' and 'shell' are currently supported",
                args.kind
            );
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "ok": false, "error": msg,
                    }))
                    .unwrap()
                );
            } else {
                eprintln!("{}", msg);
            }
            std::process::exit(1);
        }
    }
    app_socket_write_op(cmd, json, "session created");
}

/// How long a background session gets to stop.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(10);

fn run_sessions_close(args: &SessionsCloseArgs, json: bool) {
    let target = args.session.as_str();
    let candidates = if ipc::looks_like_session_id(target) {
        vec![target.to_string()]
    } else {
        ipc::list_session_ids()
    };
    let probe = |ids| discovery::discover_from(ids, &HashSet::new(), discovery::PROBE_TIMEOUT);
    let (found, mut others): (Vec<_>, Vec<_>) = probe(candidates)
        .sessions
        .into_iter()
        .partition(|s| s.id == target || s.port == target);

    let closed = match found.as_slice() {
        [s] if s.host == "direct" => stop_background_session(s).map(|()| &s.id),
        // Without the app nobody can say whose it is, so it is left alone.
        [s] if s.unresponsive && !app_socket_available() => Err(format!(
            "Session {target} is not answering. Nothing was closed."
        )),
        [_, _, ..] => Err(format!(
            "Several sessions are on {target}; pass an ID. Open: {}",
            discovery::describe(&found)
        )),
        // A session that is busy, with a stuck send for example, can't say which
        // port it has.
        [] if others.iter().any(|s| s.unresponsive) => {
            others.retain(|s| s.unresponsive);
            Err(format!(
                "No session answers for {target}. It may be {}. Nothing was closed; \
                 try again in a few seconds.",
                discovery::describe(&others)
            ))
        }
        [] if !app_socket_available() => {
            let open = probe(ipc::list_session_ids()).sessions;
            Err(if open.is_empty() {
                format!("There is no session {target}. No session is open.")
            } else {
                let open = discovery::describe(&open);
                format!("There is no session {target}. Open: {open}")
            })
        }
        // The app's, or one that only the app knows, such as a shell.
        rest => {
            let id = rest.first().map_or(target, |s| &s.id);
            let cmd = json!({ "cmd": "close_session", "session_id": id });
            return app_socket_write_op(cmd, json, "session closed");
        }
    };
    match closed {
        Ok(id) if json => {
            let out = json!({ "ok": true, "closed": id });
            println!("{}", serde_json::to_string_pretty(&out).unwrap());
        }
        Ok(_) => println!("session closed"),
        Err(e) => {
            if json {
                let out = json!({ "ok": false, "error": e });
                println!("{}", serde_json::to_string_pretty(&out).unwrap());
            } else {
                eprintln!("Error: {}", e);
            }
            std::process::exit(1);
        }
    }
}

/// Ask a background session to stop, and wait until it has. It closes its port
/// before its socket, so once the socket is gone the port is free.
fn stop_background_session(session: &discovery::ExternalSession) -> Result<(), String> {
    let started = std::time::Instant::now();
    let asked =
        send_socket_command_within(&session.socket, &json!({"cmd": "shutdown"}), CLOSE_TIMEOUT);
    if let Ok(answer) = &asked {
        if answer["ok"] != true {
            let why = answer["error"].as_str().unwrap_or("shutdown failed");
            return Err(format!("Session {} did not stop: {why}", session.id));
        }
    }
    // It may be gone before its answer got out, so an error is no verdict yet.
    // On a thread, because a connect to a Windows pipe can block.
    let (tx, rx) = std::sync::mpsc::channel();
    let socket = session.socket.clone();
    std::thread::spawn(move || {
        while !matches!(LocalStream::connect(&socket), Err(e) if ipc::error_means_not_running(e.kind()))
        {
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = tx.send(());
    });
    let left = CLOSE_TIMEOUT.saturating_sub(started.elapsed());
    rx.recv_timeout(left.max(Duration::from_millis(200)))
        .map_err(|_| {
            let pid = session.pid.map_or("?".into(), |p| p.to_string());
            let why = asked.err().map_or(String::new(), |e| format!(" ({e})"));
            format!(
                "Session {} (pid {pid}) is still open after {} s{why}",
                session.id,
                CLOSE_TIMEOUT.as_secs()
            )
        })
}

fn run_sessions_select(args: &SessionsSelectArgs, json: bool) {
    let cmd = json!({
        "cmd": "select_session",
        "session_id": args.session_id,
    });
    app_socket_write_op(cmd, json, "session selected");
}

fn run_sessions_list(json: bool) {
    // Prefer the app. Without it, ask the background sessions themselves.
    let from_app = app_socket_available()
        .then(|| send_app_command(&json!({ "cmd": "list_sessions" })))
        .and_then(|answer| {
            answer
                .map_err(|e| {
                    eprintln!(
                        "Warning: app socket query failed ({}); falling back to socket discovery.",
                        e
                    )
                })
                .ok()
        });
    let resp = from_app.unwrap_or_else(list_sessions_without_app);
    if resp.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        let err = resp
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("Unknown error");
        eprintln!("Error: {}", err);
        std::process::exit(1);
    }

    if json {
        println!("{}", serde_json::to_string_pretty(&resp).unwrap());
        return;
    }

    let empty = Vec::new();
    let sessions = resp
        .get("sessions")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty);
    if sessions.is_empty() {
        println!("No active sessions.");
        return;
    }

    println!("{:<3} {:<8} {:<10} NAME", " ", "ID", "TYPE");
    for s in sessions {
        let id = s.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let name = s.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let kind = s.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let selected = s.get("selected").and_then(|v| v.as_bool()) == Some(true);
        let marker = if selected { "->" } else { "  " };
        let short = if id.len() > 8 { &id[..8] } else { id };
        println!("{:<3} {:<8} {:<10} {}", marker, short, kind, name);
    }
}

/// The app's answer to `list_sessions`, put together from the sessions' own
/// sockets, plus which process each is in (`host`, `pid`).
fn list_sessions_without_app() -> serde_json::Value {
    let found = discovery::discover(&HashSet::new(), discovery::PROBE_TIMEOUT).sessions;
    let sessions: Vec<_> = found
        .iter()
        .map(|s| {
            json!({
                "id": s.id,
                "type": "serial",
                "name": if s.unresponsive { "(not answering)" } else { &s.port },
                "port": s.port,
                "baud": s.baud,
                "connected": s.connected,
                // The one a command without --session uses.
                "selected": found.len() == 1,
                "socket_path": s.socket,
                "host": s.host,
                "pid": s.pid,
            })
        })
        .collect();
    json!({ "ok": true, "sessions": sessions })
}

// ── Profiles ─────────────────────────────────────────────────────────────────

#[derive(clap::Args)]
struct ProfilesArgs {
    #[command(subcommand)]
    action: Option<ProfilesAction>,

    /// Output as JSON (used when no subcommand is given — same as `list`)
    #[arg(long, global = true)]
    json: bool,
}

#[derive(Subcommand)]
enum ProfilesAction {
    /// List saved profiles (default)
    List,
    /// Open a session from a saved profile. Accepts either a profile id or
    /// a display name — names are resolved via the app's profile list.
    Connect(ProfilesConnectArgs),
    /// Delete a saved profile. Accepts either a profile id or name.
    Delete(ProfilesDeleteArgs),
}

#[derive(clap::Args)]
struct ProfilesConnectArgs {
    /// Profile id or name
    name: String,
}

#[derive(clap::Args)]
struct ProfilesDeleteArgs {
    /// Profile id or name
    id: String,
}

fn run_profiles(args: &ProfilesArgs) {
    let action = args.action.as_ref().unwrap_or(&ProfilesAction::List);

    match action {
        ProfilesAction::List => run_profiles_list(args.json),
        ProfilesAction::Connect(c) => run_profiles_connect(c, args.json),
        ProfilesAction::Delete(d) => run_profiles_delete(d, args.json),
    }
}

/// Query `list_profiles` and resolve an id-or-name string to a profile id.
/// Exits with code 1 if the GUI isn't running or no match is found.
fn resolve_profile_id(id_or_name: &str, json: bool) -> String {
    if !app_socket_available() {
        let msg = format!(
            "Bothwire GUI app is not running (socket {} missing)",
            ipc::app_socket_path()
        );
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({"ok": false, "error": msg})).unwrap()
            );
        } else {
            eprintln!("{}", msg);
        }
        std::process::exit(1);
    }

    let resp = match send_app_command(&json!({ "cmd": "list_profiles" })) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    };
    let empty = Vec::new();
    let profiles = resp
        .get("profiles")
        .and_then(|v| v.as_array())
        .unwrap_or(&empty);
    for p in profiles {
        let id = p.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let name = p.get("name").and_then(|v| v.as_str()).unwrap_or("");
        if id == id_or_name || name == id_or_name {
            return id.to_string();
        }
    }
    let msg = format!("Profile not found: {:?}", id_or_name);
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({"ok": false, "error": msg})).unwrap()
        );
    } else {
        eprintln!("{}", msg);
    }
    std::process::exit(1);
}

fn run_profiles_connect(args: &ProfilesConnectArgs, json: bool) {
    let profile_id = resolve_profile_id(&args.name, json);
    let cmd = json!({
        "cmd": "connect_profile",
        "profile_id": profile_id,
    });
    app_socket_write_op(cmd, json, "profile connected");
}

fn run_profiles_delete(args: &ProfilesDeleteArgs, json: bool) {
    let profile_id = resolve_profile_id(&args.id, json);
    let cmd = json!({
        "cmd": "delete_profile",
        "profile_id": profile_id,
    });
    app_socket_write_op(cmd, json, "profile deleted");
}

fn run_profiles_list(json: bool) {
    let cmd = json!({ "cmd": "list_profiles" });
    match send_app_command(&cmd) {
        Ok(resp) => {
            if resp.get("ok").and_then(|v| v.as_bool()) != Some(true) {
                let err = resp
                    .get("error")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Unknown error");
                eprintln!("Error: {}", err);
                std::process::exit(1);
            }

            if json {
                println!("{}", serde_json::to_string_pretty(&resp).unwrap());
                return;
            }

            let empty = Vec::new();
            let profiles = resp
                .get("profiles")
                .and_then(|v| v.as_array())
                .unwrap_or(&empty);
            if profiles.is_empty() {
                println!("No saved profiles.");
                return;
            }

            println!("{:<8} {:<10} {:<24} LAST USED", "ID", "TYPE", "NAME");
            for p in profiles {
                let id = p.get("id").and_then(|v| v.as_str()).unwrap_or("");
                let name = p.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let kind = p.get("type").and_then(|v| v.as_str()).unwrap_or("");
                let last_used = p
                    .get("last_used")
                    .and_then(|v| v.as_str())
                    .unwrap_or("never");
                let short = if id.len() > 8 { &id[..8] } else { id };
                println!("{:<8} {:<10} {:<24} {}", short, kind, name, last_used);
            }
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    }
}

// ── Script ───────────────────────────────────────────────────────────────────

#[derive(clap::Args)]
struct ScriptArgs {
    #[command(subcommand)]
    action: ScriptAction,
}

#[derive(Subcommand)]
enum ScriptAction {
    /// Run a Python test script
    Run(ScriptRunArgs),
    /// Run multiple Python test scripts sequentially
    Batch(ScriptBatchArgs),
}

#[derive(clap::Args)]
struct ScriptRunArgs {
    /// Path to the Python script
    file: PathBuf,

    /// Output as JSON
    #[arg(long)]
    json: bool,

    /// Target session ID (default: auto-discover)
    #[arg(long)]
    session: Option<String>,
}

#[derive(clap::Args)]
struct ScriptBatchArgs {
    /// Paths to Python scripts
    #[arg(required = true)]
    files: Vec<PathBuf>,

    /// Do not stop on first failure (default: stop on failure)
    #[arg(long)]
    no_stop_on_failure: bool,

    /// Delay between scripts in seconds
    #[arg(long, default_value_t = 0.0)]
    delay: f64,

    /// Output as JSON
    #[arg(long)]
    json: bool,

    /// Target session ID (default: auto-discover)
    #[arg(long)]
    session: Option<String>,
}

use app_lib::scripts::{self, BatchOptions, ScriptEvent};

/// CLI wrapper: run a single script, mirroring lines to stdout/stderr.
fn execute_script(script_path: &std::path::Path, socket_path: &str) -> i32 {
    scripts::execute_script(script_path, socket_path, |ev| match ev {
        ScriptEvent::Stdout(line) => {
            let mut out = io::stdout().lock();
            let _ = writeln!(out, "{}", line);
            let _ = out.flush();
        }
        ScriptEvent::Stderr(line) => {
            let mut err = io::stderr().lock();
            let _ = writeln!(err, "{}", line);
            let _ = err.flush();
        }
    })
}

fn run_script_run(args: &ScriptRunArgs) {
    let socket_path = match find_session_socket(args.session.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    };

    let absolute = match scripts::resolve_script_path(&args.file) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    };

    if !absolute.exists() {
        if args.json {
            let out = json!({
                "ok": false,
                "file": absolute.display().to_string(),
                "exit_code": 1,
                "duration_ms": 0,
                "error": "Script not found",
            });
            println!("{}", serde_json::to_string(&out).unwrap());
        } else {
            eprintln!("Error: Script not found: {}", absolute.display());
        }
        std::process::exit(1);
    }

    if !args.json {
        println!("[SCRIPT] started: {}", absolute.display());
    }

    let start = std::time::Instant::now();
    let exit_code = execute_script(&absolute, &socket_path);
    let duration_ms = start.elapsed().as_millis();
    let passed = exit_code == 0;

    if args.json {
        let out = json!({
            "ok": passed,
            "file": absolute.display().to_string(),
            "exit_code": exit_code,
            "duration_ms": duration_ms as u64,
        });
        println!("{}", serde_json::to_string(&out).unwrap());
    } else if passed {
        println!("[SCRIPT] passed");
    } else {
        println!("[SCRIPT] failed: exit code {}", exit_code);
    }

    if !passed {
        std::process::exit(1);
    }
}

fn run_script_batch(args: &ScriptBatchArgs) {
    if args.files.is_empty() {
        eprintln!("Error: No scripts specified");
        std::process::exit(1);
    }

    let socket_path = match find_session_socket(args.session.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    };

    let stop_on_failure = !args.no_stop_on_failure;
    let total = args.files.len();
    let json_mode = args.json;

    let cancel = Arc::new(AtomicBool::new(false));
    let options = BatchOptions {
        stop_on_failure,
        delay_sec: args.delay,
    };

    let results = scripts::run_batch(&args.files, &socket_path, &options, &cancel, move |ev| {
        use app_lib::scripts::BatchEvent;
        match ev {
            BatchEvent::ScriptStarted { index, total, file } => {
                if !json_mode {
                    println!("\n--- [{}/{}] {} ---", index + 1, total, file);
                }
            }
            BatchEvent::ScriptStdout { line, .. } => {
                let mut out = io::stdout().lock();
                let _ = writeln!(out, "{}", line);
                let _ = out.flush();
            }
            BatchEvent::ScriptStderr { line, .. } => {
                let mut err = io::stderr().lock();
                let _ = writeln!(err, "{}", line);
                let _ = err.flush();
            }
            BatchEvent::ScriptSkipped { file, error, .. } => {
                if !json_mode {
                    eprintln!("Error: {}", error);
                    println!("FAIL: {} (script not found)", file);
                }
            }
            BatchEvent::ScriptFinished { result, .. } => {
                if json_mode || result.duration_ms == 0 {
                    return;
                }
                let secs = result.duration_ms as f64 / 1000.0;
                if result.passed {
                    println!("PASS: {} ({:.1}s)", result.file, secs);
                } else {
                    println!(
                        "FAIL: {} (exit code {}, {:.1}s)",
                        result.file, result.exit_code, secs
                    );
                }
            }
            BatchEvent::BatchFinished { .. } => {}
        }
    });

    let passed_count = results.iter().filter(|r| r.passed).count();
    let failed_count = results.iter().filter(|r| !r.passed).count();
    let all_passed = failed_count == 0 && results.len() == total;

    if args.json {
        let entries: Vec<serde_json::Value> = results
            .iter()
            .map(|r| {
                json!({
                    "file": r.file,
                    "passed": r.passed,
                    "exit_code": r.exit_code,
                    "duration_ms": r.duration_ms as u64,
                })
            })
            .collect();
        let out = json!({
            "ok": all_passed,
            "results": entries,
        });
        println!("{}", serde_json::to_string(&out).unwrap());
    } else {
        println!("\nBatch: {} passed, {} failed", passed_count, failed_count);
        for r in &results {
            let tag = if r.passed { "PASS" } else { "FAIL" };
            let secs = r.duration_ms as f64 / 1000.0;
            println!("  {}  {}  ({:.1}s)", tag, r.file, secs);
        }
    }

    if !all_passed {
        std::process::exit(1);
    }
}

fn run_script(args: &ScriptArgs) {
    match &args.action {
        ScriptAction::Run(a) => run_script_run(a),
        ScriptAction::Batch(a) => run_script_batch(a),
    }
}

// ── Follow ───────────────────────────────────────────────────────────────────

#[derive(clap::Args)]
struct FollowArgs {
    /// Stream hex dump lines
    #[arg(long)]
    hex: bool,

    /// Stream decoded protocol messages
    #[arg(long)]
    decoder: bool,

    /// Stream raw received data
    #[arg(long)]
    rx: bool,

    /// Stream what scripts write with log(). Only if asked for
    #[arg(long)]
    script_log: bool,

    /// Output events as raw JSON lines (one per event)
    #[arg(long)]
    json: bool,

    /// Target session ID
    #[arg(long)]
    session: Option<String>,
}

/// Print a streaming event in the requested format. Returns true so the
/// caller can reuse this from other `--follow` subcommands.
fn print_event(event: &serde_json::Value, json_mode: bool) {
    if json_mode {
        if let Ok(s) = serde_json::to_string(event) {
            println!("{}", s);
        }
        let _ = io::stdout().flush();
        return;
    }
    let event_type = event.get("event").and_then(|v| v.as_str()).unwrap_or("");
    let data = match event.get("data") {
        Some(d) => d,
        None => return,
    };
    match event_type {
        "hex" => {
            let dir = data
                .get("direction")
                .and_then(|v| v.as_str())
                .unwrap_or("??");
            let offset = data.get("offset").and_then(|v| v.as_u64()).unwrap_or(0);
            let hex = data.get("hex").and_then(|v| v.as_str()).unwrap_or("");
            let ascii = data.get("ascii").and_then(|v| v.as_str()).unwrap_or("");
            println!("{} {:08X}  {}  {}", dir, offset, hex, ascii);
        }
        "decoder" => {
            let timestamp = data.get("timestamp").and_then(|v| v.as_str()).unwrap_or("");
            let direction = data.get("direction").and_then(|v| v.as_str()).unwrap_or("");
            let decoder = data.get("decoder").and_then(|v| v.as_str()).unwrap_or("");
            let summary = data.get("summary").and_then(|v| v.as_str()).unwrap_or("");
            let time_part = match (
                timestamp.find('T'),
                timestamp.find('.').or_else(|| timestamp.find('Z')),
            ) {
                (Some(t), Some(d)) if d > t + 1 => &timestamp[t + 1..d],
                _ => timestamp,
            };
            println!("[{}] {} [{}] {}", time_part, direction, decoder, summary);
            if let Some(fields) = data.get("fields").and_then(|v| v.as_array()) {
                for field in fields {
                    let name = field.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    let value = field.get("value").and_then(|v| v.as_str()).unwrap_or("");
                    println!("  {}: {}", name, value);
                }
            }
        }
        "traffic" => {
            let ts = data["timestamp"].as_f64().unwrap_or(0.0);
            let secs = ts as u64 % 86400;
            println!(
                "{:02}:{:02}:{:02}.{:03} {} {}  {}",
                secs / 3600,
                (secs % 3600) / 60,
                secs % 60,
                ((ts - ts.floor()) * 1000.0) as u64,
                data["direction"].as_str().unwrap_or("?"),
                data["hex"].as_str().unwrap_or(""),
                data["ascii"].as_str().unwrap_or("")
            );
        }
        "rx" => {
            if let Some(text) = data.get("text").and_then(|v| v.as_str()) {
                if !text.is_empty() {
                    print!("{}", text);
                    let _ = io::stdout().flush();
                }
            }
        }
        "script-log" => println!("{}", script_log_text(data, "\n")),
        // Not data. What came before may have left the line open.
        "dropped" => status!("\n{}", dropped_text(event)),
        _ => {}
    }
    let _ = io::stdout().flush();
}

fn run_follow(args: &FollowArgs) {
    let mut channels: Vec<&str> = Vec::new();
    if args.hex {
        channels.push("hex");
    }
    if args.decoder {
        channels.push("decoder");
    }
    if args.rx {
        channels.push("rx");
    }
    if args.script_log {
        channels.push("script-log");
    }
    if channels.is_empty() {
        channels = vec!["hex", "decoder", "rx"];
    }

    let socket_path = match find_session_socket(args.session.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    };

    run_follow_loop(&socket_path, &channels, args.json);
}

/// Shared helper that connects, subscribes, prints events, and blocks until
/// Ctrl+C — used by `bothwire follow` and the three `--follow` subcommand modes.
fn run_follow_loop(socket_path: &str, channels: &[&str], json_mode: bool) {
    let mut client = StreamingSocketClient::new(socket_path);

    let on_event: EventCb = Box::new(move |event| {
        print_event(event, json_mode);
    });
    let on_response: EventCb = Box::new(move |response| {
        if json_mode {
            if let Ok(s) = serde_json::to_string(response) {
                println!("{}", s);
                let _ = io::stdout().flush();
            }
        }
        // An older Bothwire does not have every channel.
        if response.get("ok").and_then(|v| v.as_bool()) == Some(false) {
            let error = response.get("error").and_then(|v| v.as_str());
            eprintln!("Error: {}", error.unwrap_or("the session refused"));
            std::process::exit(1);
        }
    });
    let on_disconnect: DisconnectCb = Box::new(|| {
        eprintln!("Connection lost.");
        std::process::exit(1);
    });

    if let Err(e) = client.connect(on_event, on_response, on_disconnect) {
        eprintln!("Error: {}", e);
        std::process::exit(1);
    }

    if let Err(e) = client.subscribe(channels) {
        eprintln!("Error: {}", e);
        std::process::exit(1);
    }

    if !json_mode {
        eprintln!("Streaming {}... Press Ctrl+C to stop.", channels.join(", "));
    }

    // Ctrl+C handling: unsubscribe + disconnect + exit cleanly.
    let running = Arc::new(AtomicBool::new(true));
    let r = running.clone();
    ctrlc::set_handler(move || {
        r.store(false, Ordering::SeqCst);
    })
    .expect("Error setting Ctrl-C handler");

    while running.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(100));
    }

    let _ = client.unsubscribe();
    client.disconnect();
    if !json_mode {
        eprintln!("\nDisconnected.");
    }
}

// ─── main ────────────────────────────────────────────────────────────────────

fn main() {
    // Without the settings first: --help and a wrong command line need no files.
    // Nor do completions: the installer runs those, and the import should wait
    // for the first real use (gh #368).
    let cli = parse_command_line(&CliConfig::default());
    if let Commands::Completions(args) = &cli.command {
        return run_completions(args);
    }
    app_lib::upgrade::import_old_config_and_say_so();
    let (config, file) = CliConfig::load();
    let cli = parse_command_line(&config);

    match &cli.command {
        Commands::Ports(args) => run_ports(args),
        Commands::Direct(args) => run_direct(args),
        Commands::Send(args) => run_send(args),
        Commands::Hex(args) => run_hex(args),
        Commands::Decoders(args) => run_decoders(args),
        Commands::Config(args) => run_config(args),
        Commands::Settings(args) => run_settings(args, config, &file),
        Commands::Info(args) => run_info(args),
        Commands::Status(args) => run_status(args),
        Commands::Router(args) => run_router(args),
        Commands::Buffer(args) => run_buffer(args),
        Commands::Break(args) => run_break(args),
        Commands::Modem(args) => run_modem(args),
        Commands::Receive(args) => run_receive(args),
        Commands::Log(args) => run_log(args),
        Commands::Script(args) => run_script(args),
        Commands::Follow(args) => run_follow(args),
        Commands::Sessions(args) => run_sessions(args),
        Commands::Profiles(args) => run_profiles(args),
        Commands::Completions(_) => unreachable!("handled above"),
        Commands::Modbus(args) => run_modbus(args),
    }
}

// ─── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    // ── Socket client: "not running" parity with the MCP (gh #164, #172) ──

    /// A never-bound address: the socket file / pipe simply doesn't exist.
    #[test]
    fn test_send_socket_command_missing_socket_is_actionable() {
        let path = ipc::session_socket_path(&uuid::Uuid::new_v4().to_string());
        let err = send_socket_command(&path, &serde_json::json!({"cmd": "session_info"}))
            .expect_err("nothing is listening");
        assert!(err.contains("Nothing is listening"), "got: {}", err);
        assert!(err.contains(&path), "error must name the address: {}", err);
        assert!(
            err.contains("bothwire direct"),
            "error must steer to the headless path: {}",
            err
        );
        assert!(!err.contains("Socket connect error"), "got: {}", err);
    }

    /// The #164 case the MCP also covers: a *stale* socket file whose server
    /// died yields ECONNREFUSED, not ENOENT. Both must read the same to a
    /// user — the CLI and MCP share `ipc::error_means_not_running` precisely
    /// so this can't drift, so assert the CLI's own message, not the helper's.
    #[cfg(not(windows))]
    #[test]
    fn test_send_socket_command_stale_socket_is_actionable() {
        let path = ipc::session_socket_path(&uuid::Uuid::new_v4().to_string());
        let listener = ipc::LocalListener::bind(&path).unwrap();
        drop(listener); // file lingers, nothing listening → ECONNREFUSED
        assert!(std::path::Path::new(&path).exists());
        // A connect racing the listener close can still succeed on macOS; give
        // the kernel a beat so this tests the long-dead case production sees.
        std::thread::sleep(Duration::from_millis(50));

        let err = send_socket_command(&path, &serde_json::json!({"cmd": "session_info"}))
            .expect_err("stale socket has no listener");
        assert!(err.contains("Nothing is listening"), "got: {}", err);
        assert!(err.contains("stale"), "got: {}", err);
        assert!(err.contains("bothwire direct"), "got: {}", err);
        // Connecting must not unlink anything — reaping is discovery's job.
        assert!(std::path::Path::new(&path).exists());
        let _ = std::fs::remove_file(&path);
    }

    /// A connect error that is *not* "nothing is listening" must keep its raw
    /// message rather than being mislabelled as a stopped app. (An over-long
    /// address exceeds `sun_path` and fails with `InvalidInput` — one of the
    /// error kinds `error_means_not_running` deliberately excludes.)
    #[cfg(not(windows))]
    #[test]
    fn test_send_socket_command_other_errors_are_not_mislabelled() {
        let too_long = format!("/tmp/{}", "a".repeat(300));
        let err = send_socket_command(&too_long, &serde_json::json!({"cmd": "session_info"}))
            .expect_err("address exceeds sun_path");
        assert!(!err.contains("Nothing is listening"), "got: {}", err);
        assert!(err.contains("Socket connect error"), "got: {}", err);
    }

    /// `send_app_command` short-circuits before connecting when the app socket
    /// is absent, so the message names the app rather than a bare errno.
    #[test]
    fn test_app_command_without_a_running_app() {
        if ipc::socket_available(&app_socket_path()) {
            // A real Bothwire app is running on this machine (dev box) — the
            // short-circuit under test can't trigger; nothing to assert.
            return;
        }
        assert!(!app_socket_available());
        let err =
            send_app_command(&serde_json::json!({"cmd": "app_status"})).expect_err("no app socket");
        assert!(err.contains("not running"), "got: {}", err);
    }

    // ── Delegated `bothwire direct` (gh #218) ──────────────────────────────

    /// Unique, non-UUID socket address per test. Non-UUID matters: a
    /// `/tmp/bothwire-<uuid>.sock` fixture would be picked up as a real session
    /// by `ipc::list_session_ids` and by anything discovering sessions.
    fn fixture_socket(label: &str) -> String {
        use std::sync::atomic::AtomicU32;
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        ipc::socket_path(&format!("test-{}-{}-{}", label, std::process::id(), n))
    }

    /// Serve `handler` on `addr` until the test process exits: read one JSON
    /// command line per connection, write back one JSON response line.
    fn spawn_fake_server<F>(addr: &str, handler: F)
    where
        F: Fn(&serde_json::Value) -> serde_json::Value + Send + Sync + 'static,
    {
        let listener = ipc::LocalListener::bind(addr).expect("bind fixture socket");
        std::thread::spawn(move || {
            let handler = handler;
            while let Ok(stream) = listener.accept() {
                let (reader, mut writer) = match stream.into_split() {
                    Ok(halves) => halves,
                    Err(_) => continue,
                };
                let handler_ref = &handler;
                let mut reader = std::io::BufReader::new(reader);
                loop {
                    let mut line = String::new();
                    match std::io::BufRead::read_line(&mut reader, &mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                    let parsed: serde_json::Value =
                        serde_json::from_str(line.trim()).unwrap_or(json!({}));
                    let mut out = handler_ref(&parsed).to_string();
                    out.push('\n');
                    if writer.write_all(out.as_bytes()).is_err() {
                        break;
                    }
                    let _ = writer.flush();
                }
            }
        });
        // Give the listener a moment to be ready before the test connects.
        std::thread::sleep(Duration::from_millis(50));
    }

    fn direct_args(argv: &[&str]) -> DirectArgs {
        let mut full = vec!["bothwire", "direct"];
        full.extend_from_slice(argv);
        match Cli::parse_from(full).command {
            Commands::Direct(args) => args,
            _ => panic!("Expected Direct command"),
        }
    }

    /// Delegation is the default; `--standalone` is the opt-out.
    #[test]
    fn test_direct_delegates_by_default() {
        let args = direct_args(&["/dev/ttyUSB0"]);
        assert!(!args.standalone);
        assert!(!args.keep);
    }

    #[test]
    fn test_cli_parsing_direct_standalone_and_keep() {
        let args = direct_args(&["/dev/ttyUSB0", "--standalone", "--keep"]);
        assert!(args.standalone);
        assert!(args.keep);
    }

    /// The app has to receive the *whole* serial config, not just the port —
    /// otherwise a delegated `--baud 9600 --parity even` silently opens at the
    /// app's defaults.
    #[test]
    fn test_build_create_session_command_mirrors_args() {
        let args = direct_args(&[
            "/dev/ttyS0",
            "--baud",
            "9600",
            "--data-bits",
            "7",
            "--stop-bits",
            "2",
            "--parity",
            "even",
            "--flow-control",
            "hardware",
        ]);
        let cmd = build_create_session_command(&args);
        assert_eq!(cmd["cmd"], "create_session");
        assert_eq!(cmd["type"], "serial");
        assert_eq!(cmd["port"], "/dev/ttyS0");
        assert_eq!(cmd["baud"], 9600);
        assert_eq!(cmd["data_bits"], 7);
        assert_eq!(cmd["stop_bits"], 2);
        assert_eq!(cmd["parity"], "even");
        assert_eq!(cmd["flow_control"], "hardware");
    }

    /// No app, no delegation — and the decision has to be quick, since every
    /// standalone `bothwire direct` pays for it.
    #[test]
    fn test_probe_app_alive_is_false_and_fast_without_a_listener() {
        let addr = fixture_socket("no-app");
        let started = std::time::Instant::now();
        assert!(!probe_app_alive(&addr, APP_PREFLIGHT_TIMEOUT));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn test_probe_app_alive_is_true_against_a_live_app() {
        let addr = fixture_socket("live-app");
        spawn_fake_server(&addr, |_| json!({"ok": true, "running": true}));
        assert!(probe_app_alive(&addr, Duration::from_secs(2)));
        let _ = std::fs::remove_file(&addr);
    }

    /// A listener that never answers must read as "not alive" within the
    /// budget rather than hanging the CLI.
    #[test]
    fn test_probe_app_alive_times_out_on_a_wedged_app() {
        let addr = fixture_socket("wedged-app");
        let listener = ipc::LocalListener::bind(&addr).expect("bind fixture socket");
        std::thread::spawn(move || {
            let mut held = Vec::new();
            while let Ok(stream) = listener.accept() {
                held.push(stream); // accept, never respond
            }
        });
        std::thread::sleep(Duration::from_millis(50));

        let started = std::time::Instant::now();
        assert!(!probe_app_alive(&addr, APP_PREFLIGHT_TIMEOUT));
        assert!(started.elapsed() < Duration::from_secs(2));
        let _ = std::fs::remove_file(&addr);
    }

    #[test]
    fn test_create_delegated_session_returns_the_apps_session_id() {
        let addr = fixture_socket("create-ok");
        spawn_fake_server(&addr, |cmd| {
            assert_eq!(cmd["cmd"], "create_session");
            json!({"ok": true, "session_id": "9f1c8f8e-0000-4000-8000-000000000001"})
        });
        let args = direct_args(&["/dev/ttyUSB0"]);
        assert_eq!(
            create_delegated_session(&addr, &args).unwrap(),
            "9f1c8f8e-0000-4000-8000-000000000001"
        );
        let _ = std::fs::remove_file(&addr);
    }

    /// The app's rejection reason is what tells the user the port is already
    /// open, so it has to survive back to the caller verbatim.
    #[test]
    fn test_create_delegated_session_surfaces_the_apps_error() {
        let addr = fixture_socket("create-err");
        spawn_fake_server(
            &addr,
            |_| json!({"ok": false, "error": "/dev/ttyUSB0 is already open in session abc"}),
        );
        let args = direct_args(&["/dev/ttyUSB0"]);
        let err = create_delegated_session(&addr, &args).unwrap_err();
        assert!(err.contains("already open"), "unexpected error: {}", err);
        let _ = std::fs::remove_file(&addr);
    }

    #[test]
    fn test_create_delegated_session_rejects_a_missing_session_id() {
        let addr = fixture_socket("create-noid");
        spawn_fake_server(&addr, |_| json!({"ok": true}));
        let args = direct_args(&["/dev/ttyUSB0"]);
        assert!(create_delegated_session(&addr, &args).is_err());
        let _ = std::fs::remove_file(&addr);
    }

    #[test]
    fn test_close_delegated_session_round_trip() {
        let addr = fixture_socket("close");
        spawn_fake_server(&addr, |cmd| {
            if cmd["cmd"] == "close_session" && cmd["session_id"] == "sess-1" {
                json!({"ok": true})
            } else {
                json!({"ok": false, "error": "Session not found: sess-1"})
            }
        });
        assert!(close_delegated_session(&addr, "sess-1").is_ok());
        assert!(close_delegated_session(&addr, "sess-2").is_err());
        let _ = std::fs::remove_file(&addr);
    }

    /// `rx` events carry uppercase hex with no separators (`push_rx_event`);
    /// interactive mode has to turn that back into the exact bytes.
    #[test]
    fn test_decode_rx_event_bytes() {
        let event = json!({"event": "rx", "data": {"bytes": "48656C6C6F00FF"}});
        assert_eq!(
            decode_rx_event_bytes(&event).unwrap(),
            vec![0x48, 0x65, 0x6C, 0x6C, 0x6F, 0x00, 0xFF]
        );
    }

    #[test]
    fn test_decode_rx_event_bytes_rejects_malformed_payloads() {
        assert!(decode_rx_event_bytes(&json!({"event": "rx", "data": {"bytes": "ABC"}})).is_none());
        assert!(decode_rx_event_bytes(&json!({"event": "rx", "data": {"bytes": "ZZ"}})).is_none());
        assert!(decode_rx_event_bytes(&json!({"event": "rx", "data": {}})).is_none());
    }

    /// `send_hex` splits on whitespace, so unseparated hex would be parsed as
    /// one oversized byte and dropped.
    #[test]
    fn test_hex_for_send_is_whitespace_separated() {
        assert_eq!(hex_for_send(&[0x00, 0x41, 0xFF]), "00 41 FF");
        assert_eq!(hex_for_send(&[]), "");
    }

    /// Losing the session socket (app quit, session closed elsewhere) ends the
    /// background supervisor instead of leaving an orphan process behind.
    #[test]
    fn test_delegated_background_exits_when_the_session_socket_closes() {
        let addr = fixture_socket("bg-close");
        let listener = ipc::LocalListener::bind(&addr).expect("bind fixture socket");
        std::thread::spawn(move || {
            if let Ok(stream) = listener.accept() {
                drop(stream); // hang up immediately
            }
        });
        std::thread::sleep(Duration::from_millis(50));

        let running = Arc::new(AtomicBool::new(true));
        let started = std::time::Instant::now();
        run_delegated_background(&addr, &running);
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(!running.load(Ordering::SeqCst));
        let _ = std::fs::remove_file(&addr);
    }

    /// A port drop reported by the app ends the supervisor too — the polled
    /// `session_info` is the only signal for it.
    #[test]
    fn test_delegated_background_exits_when_the_port_drops() {
        let addr = fixture_socket("bg-drop");
        spawn_fake_server(
            &addr,
            |_| json!({"ok": true, "connected": false, "port": "/dev/x"}),
        );

        let running = Arc::new(AtomicBool::new(true));
        let started = std::time::Instant::now();
        run_delegated_background(&addr, &running);
        assert!(started.elapsed() < Duration::from_secs(6));
        let _ = std::fs::remove_file(&addr);
    }

    // ── Auto-reconnect (gh #183) ─────────────────────────────────────────

    fn dummy_config() -> SerialConfig {
        SerialConfig {
            baud_rate: 115200,
            data_bits: 8,
            stop_bits: 1,
            parity: "none".into(),
            flow_control: "none".into(),
        }
    }

    #[test]
    fn the_exit_key_ends_typed_input_only() {
        assert_eq!(
            before_exit_key(b"ls\r\x03", true),
            (&b"ls\r\x03"[..], false)
        );
        assert_eq!(before_exit_key(b"ls\x1dps", true), (&b"ls"[..], true));
        assert_eq!(before_exit_key(b"\x1d", true), (&b""[..], true));
        assert_eq!(before_exit_key(b"a\x1db", false), (&b"a\x1db"[..], false));
    }

    /// Ctrl-C during a retry must abandon the loop, not finish the backoff.
    #[test]
    fn test_reconnect_gives_up_when_asked_to_stop() {
        let running = Arc::new(AtomicBool::new(false));
        let holder: Arc<Mutex<Option<SerialSession>>> = Arc::new(Mutex::new(None));
        let start = std::time::Instant::now();
        let ok = reconnect_serial(
            "/dev/ttyNONEXISTENT_99",
            None,
            &dummy_config(),
            30,
            &running,
            &holder,
            &(|| |_data: &[u8]| {}),
        );
        assert!(!ok);
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "should bail immediately, not sleep out the backoff"
        );
        assert!(holder.lock().unwrap().is_none());
    }

    /// A port that never comes back gives up at the deadline and leaves the
    /// holder empty — never a half-open session.
    #[test]
    fn test_reconnect_times_out_on_a_port_that_never_returns() {
        let running = Arc::new(AtomicBool::new(true));
        let holder: Arc<Mutex<Option<SerialSession>>> = Arc::new(Mutex::new(None));
        let ok = reconnect_serial(
            "/dev/ttyNONEXISTENT_99",
            None,
            &dummy_config(),
            1,
            &running,
            &holder,
            &(|| |_data: &[u8]| {}),
        );
        assert!(!ok);
        assert!(holder.lock().unwrap().is_none());
    }

    /// Minimal openpty wrapper — mirrors the helper in serial.rs's tests.
    /// Linux-only because `serialport` can't open macOS PTYs.
    #[cfg(target_os = "linux")]
    fn pty_pair() -> (std::fs::File, String) {
        use std::ffi::CStr;
        use std::os::fd::FromRawFd;
        unsafe {
            let mut master: libc::c_int = 0;
            let mut slave: libc::c_int = 0;
            let mut name_buf = [0u8; 256];
            let ret = libc::openpty(
                &mut master,
                &mut slave,
                name_buf.as_mut_ptr() as *mut libc::c_char,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            assert_eq!(ret, 0, "openpty failed");
            let slave_name = CStr::from_ptr(name_buf.as_ptr() as *const libc::c_char)
                .to_str()
                .unwrap()
                .to_string();
            libc::close(slave);
            (std::fs::File::from_raw_fd(master), slave_name)
        }
    }

    /// The dead session's handle is closed before any retry — left open it
    /// pins the old tty number and the device can only return under a new
    /// name (gh #302). `running` is false so the loop exits at once, which
    /// isolates the release from the reopen.
    #[cfg(target_os = "linux")]
    #[test]
    fn test_reconnect_releases_the_dead_handle_first() {
        let (master, slave_path) = pty_pair();
        let session = SerialSession::open(&slave_path, &dummy_config()).unwrap();
        session.start_reader(|_| {});
        drop(master);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while session.is_connected() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!session.is_connected(), "reader never noticed the drop");
        assert!(
            session.try_clone_port().is_some(),
            "precondition: handle still open"
        );

        let running = Arc::new(AtomicBool::new(false));
        let holder: Arc<Mutex<Option<SerialSession>>> = Arc::new(Mutex::new(Some(session)));
        let ok = reconnect_serial(
            &slave_path,
            None,
            &dummy_config(),
            30,
            &running,
            &holder,
            &(|| |_data: &[u8]| {}),
        );

        assert!(!ok);
        let guard = holder.lock().unwrap();
        let dead = guard.as_ref().expect("holder keeps the session");
        assert!(
            dead.try_clone_port().is_none(),
            "the dead handle must be closed"
        );
    }

    /// The success path, and the regression this issue actually names: the old
    /// loop tested `SerialSession::open(...).is_ok()` and dropped the result,
    /// so it printed "Reconnected." while the holder still had the dead
    /// session.
    #[cfg(target_os = "linux")]
    #[test]
    fn test_reconnect_stores_the_reopened_session() {
        let (_master, slave_path) = pty_pair();

        let running = Arc::new(AtomicBool::new(true));
        let holder: Arc<Mutex<Option<SerialSession>>> = Arc::new(Mutex::new(None));
        let ok = reconnect_serial(
            &slave_path,
            None,
            &dummy_config(),
            10,
            &running,
            &holder,
            &(|| |_data: &[u8]| {}),
        );

        assert!(ok, "should reopen the port");
        let guard = holder.lock().unwrap();
        let session = guard
            .as_ref()
            .expect("reopened session must be stored back in the holder");
        assert!(session.is_connected());
    }

    #[test]
    fn test_cli_parsing_ports() {
        let cli = Cli::parse_from(["bothwire", "ports"]);
        assert!(matches!(cli.command, Commands::Ports(_)));
    }

    #[test]
    fn test_cli_parsing_ports_json() {
        let cli = Cli::parse_from(["bothwire", "ports", "--json"]);
        match cli.command {
            Commands::Ports(args) => assert!(args.json),
            _ => panic!("Expected Ports command"),
        }
    }

    #[test]
    fn test_cli_parsing_direct() {
        let cli = Cli::parse_from(["bothwire", "direct", "/dev/ttyUSB0"]);
        match cli.command {
            Commands::Direct(args) => {
                assert_eq!(args.port, "/dev/ttyUSB0");
                assert_eq!(args.baud, 115200);
                assert!(!args.background);
                assert!(!args.echo);
            }
            _ => panic!("Expected Direct command"),
        }
    }

    #[test]
    fn test_cli_parsing_direct_all_flags() {
        let cli = Cli::parse_from([
            "bothwire",
            "direct",
            "/dev/ttyS0",
            "--baud",
            "9600",
            "--data-bits",
            "7",
            "--stop-bits",
            "2",
            "--parity",
            "even",
            "--flow-control",
            "hardware",
            "--background",
            "--echo",
            "--reconnect",
            "--reconnect-timeout",
            "60",
        ]);
        match cli.command {
            Commands::Direct(args) => {
                assert_eq!(args.port, "/dev/ttyS0");
                assert_eq!(args.baud, 9600);
                assert_eq!(args.data_bits, 7);
                assert!(matches!(args.stop_bits, StopBitsOption::Two));
                assert!(matches!(args.parity, ParityOption::Even));
                assert!(matches!(args.flow_control, FlowControlOption::Hardware));
                assert!(args.background);
                assert!(args.echo);
                assert!(args.reconnect);
                assert_eq!(args.reconnect_timeout, 60);
            }
            _ => panic!("Expected Direct command"),
        }
    }

    #[test]
    fn test_cli_parsing_send() {
        let cli = Cli::parse_from(["bothwire", "send", "AT\\r\\n"]);
        match cli.command {
            Commands::Send(args) => {
                assert_eq!(args.text, "AT\\r\\n");
                assert!(!args.hex);
                assert!(!args.raw);
                assert!(args.session.is_none());
            }
            _ => panic!("Expected Send command"),
        }
    }

    #[test]
    fn test_cli_parsing_send_raw_flag() {
        let cli = Cli::parse_from(["bothwire", "send", "--raw", "literal\\r"]);
        match cli.command {
            Commands::Send(args) => {
                assert!(args.raw);
                assert!(!args.hex);
                assert_eq!(args.text, "literal\\r");
            }
            _ => panic!("Expected Send command"),
        }
    }

    #[test]
    fn test_cli_parsing_send_hex() {
        let cli = Cli::parse_from([
            "bothwire",
            "send",
            "--hex",
            "48 45 4C 4C 4F",
            "--session",
            "abc-123",
        ]);
        match cli.command {
            Commands::Send(args) => {
                assert!(args.hex);
                assert_eq!(args.session.as_deref(), Some("abc-123"));
            }
            _ => panic!("Expected Send command"),
        }
    }

    #[test]
    fn test_cli_parsing_hex_dump() {
        let cli = Cli::parse_from(["bothwire", "hex", "dump", "--json"]);
        match cli.command {
            Commands::Hex(args) => match args.action {
                HexAction::Dump(d) => assert!(d.json),
                _ => panic!("Expected Dump"),
            },
            _ => panic!("Expected Hex command"),
        }
    }

    #[test]
    fn test_cli_parsing_hex_clear() {
        let cli = Cli::parse_from(["bothwire", "hex", "clear"]);
        match cli.command {
            Commands::Hex(args) => assert!(matches!(args.action, HexAction::Clear(_))),
            _ => panic!("Expected Hex command"),
        }
    }

    #[test]
    fn test_cli_parsing_decoders_list() {
        let cli = Cli::parse_from(["bothwire", "decoders", "list"]);
        match cli.command {
            Commands::Decoders(args) => assert!(matches!(args.action, DecodersAction::List(_))),
            _ => panic!("Expected Decoders command"),
        }
    }

    #[test]
    fn test_cli_parsing_decoders_enable() {
        let cli = Cli::parse_from(["bothwire", "decoders", "enable", "at-commands"]);
        match cli.command {
            Commands::Decoders(args) => match args.action {
                DecodersAction::Enable(t) => assert_eq!(t.id, "at-commands"),
                _ => panic!("Expected Enable"),
            },
            _ => panic!("Expected Decoders command"),
        }
    }

    #[test]
    fn test_cli_parsing_decoders_disable() {
        let cli = Cli::parse_from(["bothwire", "decoders", "disable", "nmea"]);
        match cli.command {
            Commands::Decoders(args) => match args.action {
                DecodersAction::Disable(t) => assert_eq!(t.id, "nmea"),
                _ => panic!("Expected Disable"),
            },
            _ => panic!("Expected Decoders command"),
        }
    }

    #[test]
    fn test_cli_parsing_decoders_messages() {
        let cli = Cli::parse_from([
            "bothwire", "decoders", "messages", "--limit", "50", "--json",
        ]);
        match cli.command {
            Commands::Decoders(args) => match args.action {
                DecodersAction::Messages(m) => {
                    assert!(m.json);
                    assert_eq!(m.limit, Some(50));
                }
                _ => panic!("Expected Messages"),
            },
            _ => panic!("Expected Decoders command"),
        }
    }

    // ── Config command parsing ──────────────────────────────────────────

    #[test]
    fn test_cli_parsing_config_default_is_get() {
        // `bothwire config` with no subcommand should behave as `get`
        let cli = Cli::parse_from(["bothwire", "config"]);
        match cli.command {
            Commands::Config(args) => {
                assert!(args.action.is_none());
                assert!(!args.json);
                assert!(args.session.is_none());
            }
            _ => panic!("Expected Config command"),
        }
    }

    #[test]
    fn test_cli_parsing_config_default_json_flag() {
        let cli = Cli::parse_from(["bothwire", "config", "--json", "--session", "abc"]);
        match cli.command {
            Commands::Config(args) => {
                assert!(args.action.is_none());
                assert!(args.json);
                assert_eq!(args.session.as_deref(), Some("abc"));
            }
            _ => panic!("Expected Config command"),
        }
    }

    #[test]
    fn test_cli_parsing_config_get() {
        let cli = Cli::parse_from(["bothwire", "config", "get", "--json"]);
        match cli.command {
            Commands::Config(args) => match args.action {
                Some(ConfigAction::Get(g)) => {
                    assert!(g.json);
                    assert!(g.session.is_none());
                }
                _ => panic!("Expected Get"),
            },
            _ => panic!("Expected Config command"),
        }
    }

    #[test]
    fn test_cli_parsing_config_get_with_session() {
        let cli = Cli::parse_from(["bothwire", "config", "get", "--session", "sid-42"]);
        match cli.command {
            Commands::Config(args) => match args.action {
                Some(ConfigAction::Get(g)) => {
                    assert_eq!(g.session.as_deref(), Some("sid-42"));
                    assert!(!g.json);
                }
                _ => panic!("Expected Get"),
            },
            _ => panic!("Expected Config command"),
        }
    }

    #[test]
    fn test_cli_parsing_config_update_all_flags() {
        let cli = Cli::parse_from([
            "bothwire",
            "config",
            "update",
            "--baud",
            "9600",
            "--data-bits",
            "7",
            "--stop-bits",
            "2",
            "--parity",
            "Even",
            "--rts-cts",
            "--xon-xoff",
            "--json",
            "--session",
            "xyz",
        ]);
        match cli.command {
            Commands::Config(args) => match args.action {
                Some(ConfigAction::Update(u)) => {
                    assert_eq!(u.baud, Some(9600));
                    assert_eq!(u.data_bits, Some(7));
                    assert_eq!(u.stop_bits.as_deref(), Some("2"));
                    assert_eq!(u.parity.as_deref(), Some("Even"));
                    assert!(u.rts_cts);
                    assert!(u.xon_xoff);
                    assert!(!u.no_flow_control);
                    assert!(u.json);
                    assert_eq!(u.session.as_deref(), Some("xyz"));
                }
                _ => panic!("Expected Update"),
            },
            _ => panic!("Expected Config command"),
        }
    }

    #[test]
    fn test_cli_parsing_config_update_no_flow_control() {
        let cli = Cli::parse_from(["bothwire", "config", "update", "--no-flow-control"]);
        match cli.command {
            Commands::Config(args) => match args.action {
                Some(ConfigAction::Update(u)) => {
                    assert!(u.no_flow_control);
                    assert!(!u.rts_cts);
                    assert!(!u.xon_xoff);
                    assert!(u.baud.is_none());
                }
                _ => panic!("Expected Update"),
            },
            _ => panic!("Expected Config command"),
        }
    }

    #[test]
    fn test_cli_parsing_settings_show() {
        let cli = Cli::parse_from(["bothwire", "settings", "show"]);
        match cli.command {
            Commands::Settings(args) => assert!(matches!(args.action, SettingsAction::Show)),
            _ => panic!("Expected Settings command"),
        }
    }

    #[test]
    fn test_cli_parsing_settings_set() {
        let cli = Cli::parse_from(["bothwire", "settings", "set", "default_baud", "9600"]);
        match cli.command {
            Commands::Settings(args) => match args.action {
                SettingsAction::Set(s) => {
                    assert_eq!(s.key, "default_baud");
                    assert_eq!(s.value, "9600");
                }
                _ => panic!("Expected Set"),
            },
            _ => panic!("Expected Settings command"),
        }
    }

    #[test]
    fn test_cli_parsing_settings_reset() {
        let cli = Cli::parse_from(["bothwire", "settings", "reset"]);
        match cli.command {
            Commands::Settings(args) => assert!(matches!(args.action, SettingsAction::Reset)),
            _ => panic!("Expected Settings command"),
        }
    }

    #[test]
    fn test_cli_parsing_settings_path() {
        let cli = Cli::parse_from(["bothwire", "settings", "path"]);
        match cli.command {
            Commands::Settings(args) => assert!(matches!(args.action, SettingsAction::Path)),
            _ => panic!("Expected Settings command"),
        }
    }

    #[test]
    fn test_cli_parsing_info() {
        let cli = Cli::parse_from(["bothwire", "info", "--session", "test-id", "--json"]);
        match cli.command {
            Commands::Info(args) => {
                assert!(args.json);
                assert_eq!(args.session.as_deref(), Some("test-id"));
            }
            _ => panic!("Expected Info command"),
        }
    }

    #[test]
    fn test_cli_parsing_status() {
        let cli = Cli::parse_from(["bothwire", "status", "--json"]);
        match cli.command {
            Commands::Status(args) => assert!(args.json),
            _ => panic!("Expected Status command"),
        }
    }

    #[test]
    fn test_ports_command_doesnt_crash() {
        // available_ports() should succeed (may return empty list)
        let result = serial::available_ports();
        assert!(result.is_ok());
    }

    #[test]
    fn test_socket_client_encode() {
        let cmd = json!({ "cmd": "send", "data": "hello" });
        let encoded = serde_json::to_string(&cmd).unwrap();
        assert!(encoded.contains("\"cmd\":\"send\""));
        assert!(encoded.contains("\"data\":\"hello\""));
    }

    #[test]
    fn test_cli_config_defaults() {
        let config = CliConfig::default();
        assert!(config.default_baud.is_none());
        assert!(config.default_data_bits.is_none());
        assert!(config.json_output.is_none());
    }

    #[test]
    fn test_cli_config_roundtrip() {
        let config = CliConfig {
            default_baud: Some(9600),
            default_data_bits: Some(7),
            default_stop_bits: Some(2),
            default_parity: Some("even".into()),
            default_flow_control: Some("hardware".into()),
            json_output: Some(true),
        };
        let json = serde_json::to_string(&config).unwrap();
        let loaded: CliConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded.default_baud, Some(9600));
        assert_eq!(loaded.default_data_bits, Some(7));
        assert_eq!(loaded.json_output, Some(true));
    }

    // ── The values of `bothwire settings` as defaults (gh #431) ───────────

    fn all_settings() -> CliConfig {
        CliConfig {
            default_baud: Some(9600),
            default_data_bits: Some(7),
            default_stop_bits: Some(2),
            default_parity: Some("even".into()),
            default_flow_control: Some("hardware".into()),
            json_output: Some(true),
        }
    }

    fn parse_set(config: &CliConfig, line: &str) -> Commands {
        let command = with_settings(Cli::command(), config);
        let matches = command
            .try_get_matches_from(line.split(' '))
            .unwrap_or_else(|e| panic!("{line}: {e}"));
        Cli::from_arg_matches(&matches).unwrap().command
    }

    #[test]
    fn test_settings_are_the_defaults_of_direct() {
        let opened = |config: &CliConfig, line: &str| {
            let Commands::Direct(args) = parse_set(config, line) else {
                panic!("{line}");
            };
            let c = build_create_session_command(&args);
            let show = |key: &str| c[key].to_string().replace('"', "");
            ["baud", "data_bits", "stop_bits", "parity", "flow_control"]
                .map(show)
                .join(" ")
        };
        let (none, all) = (CliConfig::default(), all_settings());
        assert_eq!(opened(&none, "bothwire direct p"), "115200 8 1 none none");
        assert_eq!(opened(&all, "bothwire direct p"), "9600 7 2 even hardware");
        // What is given wins, also when it is the built-in default.
        let given = "bothwire direct p -b 115200 --data-bits 8 --stop-bits 1 --parity none \
                     --flow-control none";
        assert_eq!(opened(&all, given), "115200 8 1 none none");
        assert_eq!(
            opened(&all, "bothwire direct p --baud 4800"),
            "4800 7 2 even hardware"
        );
    }

    #[test]
    fn test_settings_are_the_defaults_of_router_start() {
        let start = |line: &str| {
            let Commands::Router(RouterArgs {
                action: RouterAction::Start(args),
                ..
            }) = parse_set(&all_settings(), line)
            else {
                panic!("{line}");
            };
            args
        };
        let args = start("bothwire router start a b");
        assert_eq!((args.baud_a, args.baud_b, args.data_bits), (9600, 9600, 7));
        assert_eq!(args.stop_bits.as_u8(), 2);
        assert_eq!(args.parity.to_string(), "even");
        assert_eq!(args.flow_control.to_string(), "hardware");
        assert!(args.json);
        let args = start("bothwire router start a b --baud-b 115200");
        assert_eq!((args.baud_a, args.baud_b), (9600, 115200));
    }

    #[test]
    fn test_settings_are_the_defaults_of_modbus() {
        let line = "bothwire modbus read-holding 0 --rtu p --data-bits 8";
        let Commands::Modbus(ModbusArgs {
            action: ModbusAction::ReadHolding(args),
        }) = parse_set(&all_settings(), line)
        else {
            panic!("{line}");
        };
        let args = args.transport;
        assert_eq!((args.baud, args.data_bits), (9600, 8));
        assert_eq!(args.stop_bits.as_u8(), 2);
        assert_eq!(args.parity.to_string(), "even");
        assert!(args.json);
    }

    /// "What you leave out stays as it is."
    #[test]
    fn test_settings_do_not_change_an_open_port() {
        let Commands::Config(ConfigArgs {
            action: Some(ConfigAction::Update(args)),
            ..
        }) = parse_set(&all_settings(), "bothwire config update --rts-cts")
        else {
            panic!("config update");
        };
        assert!(args.baud.is_none() && args.data_bits.is_none());
        assert!(args.stop_bits.is_none() && args.parity.is_none());
    }

    #[test]
    fn test_json_output_is_the_default_of_json() {
        let json = |config: &CliConfig, line: &str| match parse_set(config, line) {
            Commands::Status(a) => a.json,
            Commands::Send(a) => a.json,
            Commands::Sessions(a) => a.json,
            Commands::Config(ConfigArgs {
                action: Some(ConfigAction::Get(a)),
                ..
            }) => a.json,
            Commands::Router(RouterArgs {
                action: RouterAction::Status(a),
                ..
            }) => a.json,
            _ => panic!("{line}"),
        };
        let (off, on) = (CliConfig::default(), all_settings());
        for line in [
            "bothwire status",
            "bothwire sessions",
            "bothwire sessions list",
            "bothwire router status",
        ] {
            assert!(!json(&off, line), "{line}");
            assert!(json(&on, line), "{line}");
            assert!(json(&off, &format!("{line} --json")), "{line}");
            assert!(!json(&on, &format!("{line} --json=false")), "{line}");
        }
        // It takes no value from the next word.
        assert!(json(&off, "bothwire send --json x"));
        // An option of the group counts for each of its commands.
        assert!(!json(&on, "bothwire sessions --json=false list"));
        assert!(!json(&on, "bothwire router --json=false status"));
        assert!(!json(&on, "bothwire config --json=false get"));
        assert!(json(&off, "bothwire router --json status"));
    }

    /// A new option that a setting should be the default of shows up here, if it
    /// has the usual name.
    #[test]
    fn test_help_names_the_setting_of_every_default() {
        fn check(command: &clap::Command) {
            for arg in command.get_arguments() {
                let id = arg.get_id().as_str();
                let help = arg.get_help().map(|h| h.to_string()).unwrap_or_default();
                let defaults = arg.get_default_values();
                match setting_of(id) {
                    Some(key) if !defaults.is_empty() => {
                        assert!(help.ends_with(&format!(" [setting: {key}]")), "{help}");
                        let value = all_settings().get(key).unwrap();
                        assert_eq!(defaults, [value.as_str()], "{id}");
                    }
                    _ => assert!(!help.contains("[setting:"), "{id}: {help}"),
                }
            }
            command.get_subcommands().for_each(check);
        }
        let mut command = with_settings(Cli::command(), &all_settings());
        command.build();
        check(&command);
    }

    #[test]
    fn test_settings_accept_exactly_what_the_options_accept() {
        for (key, option, values) in [
            (
                "default_baud",
                "--baud",
                "1 9600 4294967295 4294967296 -1 x",
            ),
            ("default_stop_bits", "--stop-bits", "0 1 1.5 2 3 one"),
            ("default_parity", "--parity", "none odd even Even mark N"),
            (
                "default_flow_control",
                "--flow-control",
                "none hardware software rtscts",
            ),
        ] {
            for value in values.split(' ') {
                let option = format!("{option}={value}");
                let parsed = Cli::try_parse_from(["bothwire", "direct", "p", &option]);
                let checked = check_setting(key, value);
                assert_eq!(checked.is_ok(), parsed.is_ok(), "{key} {value}");
            }
        }
        // The parser leaves these to the port, which can't open with them.
        for (key, value) in [
            ("default_baud", "0"),
            ("default_data_bits", "4"),
            ("default_data_bits", "9"),
        ] {
            assert!(check_setting(key, value).is_err(), "{key} {value}");
        }
        assert_eq!(check_setting("default_data_bits", "5"), Ok(()));
        assert_eq!(check_setting("json_output", "false"), Ok(()));
        assert!(check_setting("json_output", "yes").is_err());
    }

    #[test]
    fn test_parity_option_display() {
        assert_eq!(ParityOption::None.to_string(), "none");
        assert_eq!(ParityOption::Odd.to_string(), "odd");
        assert_eq!(ParityOption::Even.to_string(), "even");
    }

    #[test]
    fn test_stop_bits_as_u8() {
        assert_eq!(StopBitsOption::One.as_u8(), 1);
        assert_eq!(StopBitsOption::Two.as_u8(), 2);
    }

    #[test]
    fn test_flow_control_display() {
        assert_eq!(FlowControlOption::None.to_string(), "none");
        assert_eq!(FlowControlOption::Hardware.to_string(), "hardware");
        assert_eq!(FlowControlOption::Software.to_string(), "software");
    }

    // ── Router command parsing ──────────────────────────────────────────────

    #[test]
    fn test_cli_parsing_router_start() {
        let cli = Cli::parse_from([
            "bothwire",
            "router",
            "start",
            "/dev/ttyUSB0",
            "/dev/ttyUSB1",
        ]);
        match cli.command {
            Commands::Router(args) => match args.action {
                RouterAction::Start(s) => {
                    assert_eq!(s.port_a, "/dev/ttyUSB0");
                    assert_eq!(s.port_b, "/dev/ttyUSB1");
                    assert_eq!(s.baud_a, 115200);
                    assert_eq!(s.baud_b, 115200);
                    assert_eq!(s.data_bits, 8);
                    assert!(!s.json);
                    assert!(!s.follow);
                }
                _ => panic!("Expected Start"),
            },
            _ => panic!("Expected Router command"),
        }
    }

    #[test]
    fn test_cli_parsing_router_start_all_flags() {
        let cli = Cli::parse_from([
            "bothwire",
            "router",
            "start",
            "/dev/ttyS0",
            "/dev/ttyS1",
            "--baud-a",
            "9600",
            "--baud-b",
            "19200",
            "--data-bits",
            "7",
            "--stop-bits",
            "2",
            "--parity",
            "even",
            "--flow-control",
            "hardware",
            "--json",
            "--follow",
        ]);
        match cli.command {
            Commands::Router(args) => match args.action {
                RouterAction::Start(s) => {
                    assert_eq!(s.port_a, "/dev/ttyS0");
                    assert_eq!(s.port_b, "/dev/ttyS1");
                    assert_eq!(s.baud_a, 9600);
                    assert_eq!(s.baud_b, 19200);
                    assert_eq!(s.data_bits, 7);
                    assert!(matches!(s.stop_bits, StopBitsOption::Two));
                    assert!(matches!(s.parity, ParityOption::Even));
                    assert!(matches!(s.flow_control, FlowControlOption::Hardware));
                    assert!(s.json);
                    assert!(s.follow);
                }
                _ => panic!("Expected Start"),
            },
            _ => panic!("Expected Router command"),
        }
    }

    #[test]
    fn test_cli_parsing_router_stop() {
        let cli = Cli::parse_from(["bothwire", "router", "stop"]);
        match cli.command {
            Commands::Router(args) => assert!(matches!(args.action, RouterAction::Stop)),
            _ => panic!("Expected Router command"),
        }
    }

    #[test]
    fn test_cli_parsing_router_pause() {
        let cli = Cli::parse_from(["bothwire", "router", "pause"]);
        match cli.command {
            Commands::Router(args) => assert!(matches!(args.action, RouterAction::Pause)),
            _ => panic!("Expected Router command"),
        }
    }

    #[test]
    fn test_cli_parsing_router_resume() {
        let cli = Cli::parse_from(["bothwire", "router", "resume"]);
        match cli.command {
            Commands::Router(args) => assert!(matches!(args.action, RouterAction::Resume)),
            _ => panic!("Expected Router command"),
        }
    }

    #[test]
    fn test_cli_parsing_router_emergency_stop() {
        let cli = Cli::parse_from(["bothwire", "router", "emergency-stop"]);
        match cli.command {
            Commands::Router(args) => assert!(matches!(args.action, RouterAction::EmergencyStop)),
            _ => panic!("Expected Router command"),
        }
    }

    #[test]
    fn test_cli_parsing_router_status() {
        let cli = Cli::parse_from(["bothwire", "router", "status", "--json"]);
        match cli.command {
            Commands::Router(args) => match args.action {
                RouterAction::Status(s) => assert!(s.json),
                _ => panic!("Expected Status"),
            },
            _ => panic!("Expected Router command"),
        }
    }

    #[test]
    fn test_cli_parsing_router_traffic() {
        let cli = Cli::parse_from([
            "bothwire",
            "router",
            "traffic",
            "--json",
            "--limit",
            "100",
            "--direction",
            "a2b",
            "--follow",
        ]);
        match cli.command {
            Commands::Router(args) => match args.action {
                RouterAction::Traffic(t) => {
                    assert!(t.json);
                    assert_eq!(t.limit, Some(100));
                    assert_eq!(t.direction, Some(TrafficDirection::AToB));
                    assert!(t.follow);
                }
                _ => panic!("Expected Traffic"),
            },
            _ => panic!("Expected Router command"),
        }
    }

    #[test]
    fn test_cli_parsing_router_clear() {
        let cli = Cli::parse_from(["bothwire", "router", "clear"]);
        match cli.command {
            Commands::Router(args) => assert!(matches!(args.action, RouterAction::Clear)),
            _ => panic!("Expected Router command"),
        }
    }

    // ── Log command parsing ────────────────────────────────────────────────

    #[test]
    fn test_cli_parsing_log_start() {
        let cli = Cli::parse_from(["bothwire", "log", "start", "session.log"]);
        match cli.command {
            Commands::Log(args) => match args.action {
                LogAction::Start(s) => {
                    assert_eq!(s.path, "session.log");
                    assert!(!s.timestamped);
                    assert!(!s.json);
                    assert!(s.session.is_none());
                }
                _ => panic!("Expected Start"),
            },
            _ => panic!("Expected Log command"),
        }
    }

    #[test]
    fn test_cli_parsing_log_start_all_flags() {
        let cli = Cli::parse_from([
            "bothwire",
            "log",
            "start",
            "/tmp/foo.log",
            "--timestamped",
            "--json",
            "--session",
            "abc-123",
        ]);
        match cli.command {
            Commands::Log(args) => match args.action {
                LogAction::Start(s) => {
                    assert_eq!(s.path, "/tmp/foo.log");
                    assert!(s.timestamped);
                    assert!(s.json);
                    assert_eq!(s.session.as_deref(), Some("abc-123"));
                }
                _ => panic!("Expected Start"),
            },
            _ => panic!("Expected Log command"),
        }
    }

    #[test]
    fn test_cli_parsing_log_stop() {
        let cli = Cli::parse_from(["bothwire", "log", "stop"]);
        match cli.command {
            Commands::Log(args) => match args.action {
                LogAction::Stop(s) => {
                    assert!(!s.json);
                    assert!(s.session.is_none());
                }
                _ => panic!("Expected Stop"),
            },
            _ => panic!("Expected Log command"),
        }
    }

    #[test]
    fn test_cli_parsing_log_stop_all_flags() {
        let cli = Cli::parse_from(["bothwire", "log", "stop", "--json", "--session", "xyz-999"]);
        match cli.command {
            Commands::Log(args) => match args.action {
                LogAction::Stop(s) => {
                    assert!(s.json);
                    assert_eq!(s.session.as_deref(), Some("xyz-999"));
                }
                _ => panic!("Expected Stop"),
            },
            _ => panic!("Expected Log command"),
        }
    }

    #[test]
    fn test_cli_parsing_log_requires_subcommand() {
        let result = Cli::try_parse_from(["bothwire", "log"]);
        assert!(result.is_err());
    }

    // ── Script command parsing ──────────────────────────────────────────

    #[test]
    fn test_cli_parsing_script_run() {
        let cli = Cli::parse_from(["bothwire", "script", "run", "/tmp/test.py"]);
        match cli.command {
            Commands::Script(args) => match args.action {
                ScriptAction::Run(r) => {
                    assert_eq!(r.file, PathBuf::from("/tmp/test.py"));
                    assert!(!r.json);
                    assert!(r.session.is_none());
                }
                _ => panic!("Expected Run"),
            },
            _ => panic!("Expected Script command"),
        }
    }

    #[test]
    fn test_cli_parsing_script_run_all_flags() {
        let cli = Cli::parse_from([
            "bothwire",
            "script",
            "run",
            "./relative/path.py",
            "--json",
            "--session",
            "abc-123",
        ]);
        match cli.command {
            Commands::Script(args) => match args.action {
                ScriptAction::Run(r) => {
                    assert_eq!(r.file, PathBuf::from("./relative/path.py"));
                    assert!(r.json);
                    assert_eq!(r.session.as_deref(), Some("abc-123"));
                }
                _ => panic!("Expected Run"),
            },
            _ => panic!("Expected Script command"),
        }
    }

    #[test]
    fn test_cli_parsing_script_batch() {
        let cli = Cli::parse_from([
            "bothwire",
            "script",
            "batch",
            "/tmp/a.py",
            "/tmp/b.py",
            "/tmp/c.py",
        ]);
        match cli.command {
            Commands::Script(args) => match args.action {
                ScriptAction::Batch(b) => {
                    assert_eq!(b.files.len(), 3);
                    assert_eq!(b.files[0], PathBuf::from("/tmp/a.py"));
                    assert_eq!(b.files[2], PathBuf::from("/tmp/c.py"));
                    assert!(!b.no_stop_on_failure);
                    assert_eq!(b.delay, 0.0);
                    assert!(!b.json);
                }
                _ => panic!("Expected Batch"),
            },
            _ => panic!("Expected Script command"),
        }
    }

    #[test]
    fn test_cli_parsing_script_batch_all_flags() {
        let cli = Cli::parse_from([
            "bothwire",
            "script",
            "batch",
            "/tmp/a.py",
            "/tmp/b.py",
            "--no-stop-on-failure",
            "--delay",
            "2.5",
            "--json",
            "--session",
            "xyz-999",
        ]);
        match cli.command {
            Commands::Script(args) => match args.action {
                ScriptAction::Batch(b) => {
                    assert_eq!(b.files.len(), 2);
                    assert!(b.no_stop_on_failure);
                    assert!((b.delay - 2.5).abs() < f64::EPSILON);
                    assert!(b.json);
                    assert_eq!(b.session.as_deref(), Some("xyz-999"));
                }
                _ => panic!("Expected Batch"),
            },
            _ => panic!("Expected Script command"),
        }
    }

    #[test]
    fn test_cli_parsing_script_requires_subcommand() {
        let result = Cli::try_parse_from(["bothwire", "script"]);
        assert!(result.is_err());
    }

    #[test]
    fn test_cli_parsing_script_batch_requires_files() {
        let result = Cli::try_parse_from(["bothwire", "script", "batch"]);
        assert!(result.is_err());
    }

    // should_stop_after and resolve_script_path are unit-tested in the
    // scripts module (src-tauri/src/scripts.rs) — no need to duplicate.

    // ── Follow command parsing ────────────────────────────────────────────

    #[test]
    fn a_script_log_line_suits_the_terminal() {
        let data = json!({"level": "fail", "text": "no answer\nto AT\n"});
        assert_eq!(
            script_log_text(&data, "\r\n"),
            "[script:fail] no answer\r\nto AT"
        );
    }

    #[test]
    fn test_cli_parsing_follow_defaults() {
        let cli = Cli::parse_from(["bothwire", "follow"]);
        match cli.command {
            Commands::Follow(args) => {
                assert!(!args.hex);
                assert!(!args.decoder);
                assert!(!args.rx);
                assert!(!args.json);
                assert!(args.session.is_none());
            }
            _ => panic!("Expected Follow command"),
        }
    }

    #[test]
    fn test_cli_parsing_follow_all_flags() {
        let cli = Cli::parse_from([
            "bothwire",
            "follow",
            "--hex",
            "--decoder",
            "--rx",
            "--json",
            "--session",
            "abc-123",
        ]);
        match cli.command {
            Commands::Follow(args) => {
                assert!(args.hex);
                assert!(args.decoder);
                assert!(args.rx);
                assert!(args.json);
                assert_eq!(args.session.as_deref(), Some("abc-123"));
            }
            _ => panic!("Expected Follow command"),
        }
    }

    #[test]
    fn test_cli_parsing_follow_single_channel() {
        let cli = Cli::parse_from(["bothwire", "follow", "--rx"]);
        match cli.command {
            Commands::Follow(args) => {
                assert!(!args.hex);
                assert!(!args.decoder);
                assert!(args.rx);
            }
            _ => panic!("Expected Follow command"),
        }
    }

    // ── --follow flag on existing commands ────────────────────────────────

    #[test]
    fn test_cli_parsing_hex_dump_follow() {
        let cli = Cli::parse_from(["bothwire", "hex", "dump", "--follow"]);
        match cli.command {
            Commands::Hex(args) => match args.action {
                HexAction::Dump(d) => {
                    assert!(d.follow);
                }
                _ => panic!("Expected Dump"),
            },
            _ => panic!("Expected Hex command"),
        }
    }

    #[test]
    fn test_cli_parsing_decoders_messages_follow() {
        let cli = Cli::parse_from(["bothwire", "decoders", "messages", "--follow"]);
        match cli.command {
            Commands::Decoders(args) => match args.action {
                DecodersAction::Messages(m) => {
                    assert!(m.follow);
                }
                _ => panic!("Expected Messages"),
            },
            _ => panic!("Expected Decoders command"),
        }
    }

    #[test]
    fn test_cli_parsing_receive_follow() {
        let cli = Cli::parse_from(["bothwire", "receive", "--follow"]);
        match cli.command {
            Commands::Receive(args) => {
                assert!(args.follow);
                assert!(args.wait_for.is_none());
                assert!(args.wait_for_regex.is_none());
            }
            _ => panic!("Expected Receive command"),
        }
    }

    // ── StreamingSocketClient sanity tests ────────────────────────────────

    #[test]
    fn test_streaming_client_not_connected_send_errors() {
        let client = StreamingSocketClient::new("/nonexistent/path.sock");
        let result = client.send(&json!({"cmd":"subscribe","channels":["hex"]}));
        assert!(result.is_err());
    }

    /// `bothwire receive --timeout N` waits N seconds for the session, not 10
    /// (gh #363).
    #[test]
    fn test_wait_deadline_outlasts_the_sessions_own_wait() {
        assert_eq!(wait_deadline(30.0), Duration::from_secs(35));
        assert_eq!(wait_deadline(0.5), SOCKET_REQUEST_TIMEOUT);
        for unusable in [-1.0, f64::INFINITY, 1e300] {
            assert_eq!(wait_deadline(unusable), SOCKET_REQUEST_TIMEOUT);
        }
    }

    /// The deadline ends a command nothing answers, on every platform.
    #[test]
    fn test_send_socket_command_gives_up_at_its_deadline() {
        let path = ipc::socket_path(&format!("bothwire-silent-{}", std::process::id()));
        let listener = ipc::LocalListener::bind(&path).unwrap();
        let held = std::thread::spawn(move || {
            let stream = listener.accept();
            std::thread::sleep(Duration::from_millis(1500));
            drop(stream);
        });
        let started = std::time::Instant::now();
        let err =
            send_socket_command_within(&path, &json!({"cmd": "ping"}), Duration::from_millis(200))
                .unwrap_err();
        assert_eq!(err, "Socket read timeout");
        assert!(started.elapsed() < Duration::from_secs(1));
        held.join().unwrap();
        let _ = std::fs::remove_file(&path);
    }

    /// Regression: a session-socket response larger than the 4 KiB read buffer
    /// must not be truncated by the `client_hello` two-line accounting (gh #221).
    #[test]
    fn test_send_socket_command_handles_large_session_response() {
        use app_lib::decoders::DecoderEngine;
        use app_lib::hex_store::HexStore;
        use app_lib::logger::SessionLogger;
        use app_lib::script_server::{
            null_sink, BreakpointGate, ReceiveBuffer, RxObservers, ScriptDeps, ScriptServer,
            StepGate,
        };

        // A real UUID: `send_socket_command` only says hello on a *session*
        // address, and that is keyed off the address shape.
        let session_id = format!("{:08x}-0000-4000-8000-000000000001", std::process::id());
        let socket_path = ipc::session_socket_path(&session_id);
        let hex_store = Arc::new(Mutex::new(HexStore::new()));
        let deps = Arc::new(ScriptDeps {
            session: Arc::new(Mutex::new(None)),
            hex_store: hex_store.clone(),
            decoder_engine: Arc::new(Mutex::new(DecoderEngine::with_defaults())),
            receive_buffer: Arc::new(ReceiveBuffer::new()),
            logger: Arc::new(Mutex::new(SessionLogger::new())),
            rx_observers: Arc::new(RxObservers::new()),
            script_log_observers: Arc::new(RxObservers::new()),
            event_sink: null_sink(),
            breakpoint_gate: Arc::new(BreakpointGate::new()),
            step_gate: Arc::new(StepGate::new()),
            current_run_id: Arc::new(Mutex::new(None)),
            shutdown: app_lib::script_server::no_shutdown(),
            host_pid: None,
            activity: Arc::new(app_lib::activity::ActivityLog::new()),
            attached_clients: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        });
        let mut server = ScriptServer::new(&session_id);
        server.start(deps);
        std::thread::sleep(Duration::from_millis(200));

        // ~200 hex lines ≈ 30 KB of JSON — well past one 4 KiB read.
        hex_store.lock().unwrap().append_rx(&[0x41u8; 16 * 200]);

        let resp = send_socket_command(&socket_path, &serde_json::json!({"cmd": "hex_dump"}));
        server.stop();
        let _ = std::fs::remove_file(&socket_path);

        let resp = resp.expect("hex_dump should parse");
        assert_eq!(resp["ok"], true);
        assert_eq!(resp["entries"].as_array().unwrap().len(), 200);
    }

    #[test]
    fn test_streaming_client_connect_nonexistent_path() {
        let mut client = StreamingSocketClient::new(&ipc::socket_path("no-such-socket-xyz"));
        let result = client.connect(Box::new(|_| {}), Box::new(|_| {}), Box::new(|| {}));
        assert!(result.is_err());
    }

    #[test]
    fn test_streaming_client_event_vs_response_routing() {
        // Stand up a minimal script server, subscribe, send one raw command,
        // then verify that the client sees an event line routed to on_event
        // and a subscribe-response line routed to on_response.
        use app_lib::decoders::DecoderEngine;
        use app_lib::hex_store::HexStore;
        use app_lib::logger::SessionLogger;
        use app_lib::script_server::{
            null_sink, BreakpointGate, ReceiveBuffer, RxObservers, ScriptDeps, ScriptServer,
            StepGate,
        };

        let session_id = format!("stream-client-{}", std::process::id());
        let socket_path = ipc::session_socket_path(&session_id);
        let hex_store = Arc::new(Mutex::new(HexStore::new()));
        let deps = Arc::new(ScriptDeps {
            session: Arc::new(Mutex::new(None)),
            hex_store: hex_store.clone(),
            decoder_engine: Arc::new(Mutex::new(DecoderEngine::with_defaults())),
            receive_buffer: Arc::new(ReceiveBuffer::new()),
            logger: Arc::new(Mutex::new(SessionLogger::new())),
            rx_observers: Arc::new(RxObservers::new()),
            script_log_observers: Arc::new(RxObservers::new()),
            event_sink: null_sink(),
            breakpoint_gate: Arc::new(BreakpointGate::new()),
            step_gate: Arc::new(StepGate::new()),
            current_run_id: Arc::new(Mutex::new(None)),
            shutdown: app_lib::script_server::no_shutdown(),
            host_pid: None,
            activity: Arc::new(app_lib::activity::ActivityLog::new()),
            attached_clients: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        });
        let mut server = ScriptServer::new(&session_id);
        server.start(deps);
        std::thread::sleep(Duration::from_millis(200));

        let events: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
        let responses: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
        let e = events.clone();
        let r = responses.clone();

        let mut client = StreamingSocketClient::new(&socket_path);
        client
            .connect(
                Box::new(move |ev| e.lock().unwrap().push(ev.clone())),
                Box::new(move |rp| r.lock().unwrap().push(rp.clone())),
                Box::new(|| {}),
            )
            .unwrap();

        client.subscribe(&["hex"]).unwrap();
        // Wait for subscribe response.
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while responses.lock().unwrap().is_empty() {
            if std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            !responses.lock().unwrap().is_empty(),
            "no subscribe response received"
        );

        // Emit a hex line and wait for the event.
        hex_store.lock().unwrap().append_rx(&[0x41u8; 16]);
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while events.lock().unwrap().is_empty() {
            if std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let captured = events.lock().unwrap();
        assert!(!captured.is_empty(), "no event received");
        assert_eq!(captured[0]["event"], "hex");

        drop(captured);
        client.disconnect();
        server.stop();
    }

    // ── Sessions command parsing ───────────────────────────────────────────

    #[test]
    fn test_cli_parsing_sessions_default_list() {
        // Bare `bothwire sessions` should parse — action defaults to List.
        let cli = Cli::parse_from(["bothwire", "sessions"]);
        match cli.command {
            Commands::Sessions(args) => {
                assert!(args.action.is_none());
                assert!(!args.json);
            }
            _ => panic!("Expected Sessions command"),
        }
    }

    #[test]
    fn test_cli_parsing_sessions_list_explicit() {
        let cli = Cli::parse_from(["bothwire", "sessions", "list"]);
        match cli.command {
            Commands::Sessions(args) => {
                assert!(matches!(args.action, Some(SessionsAction::List)));
            }
            _ => panic!("Expected Sessions command"),
        }
    }

    #[test]
    fn test_cli_parsing_sessions_list_json() {
        let cli = Cli::parse_from(["bothwire", "sessions", "--json"]);
        match cli.command {
            Commands::Sessions(args) => assert!(args.json),
            _ => panic!("Expected Sessions command"),
        }
    }

    #[test]
    fn test_cli_parsing_sessions_create() {
        let cli = Cli::parse_from(["bothwire", "sessions", "create", "--kind", "shell"]);
        match cli.command {
            Commands::Sessions(args) => match args.action {
                Some(SessionsAction::Create(c)) => {
                    assert_eq!(c.kind, "shell");
                    assert_eq!(c.port, None);
                }
                _ => panic!("Expected Create"),
            },
            _ => panic!("Expected Sessions command"),
        }
    }

    #[test]
    fn test_cli_parsing_sessions_create_serial_with_all_args() {
        let cli = Cli::parse_from([
            "bothwire",
            "sessions",
            "create",
            "--kind",
            "serial",
            "--port",
            "/dev/ttyUSB3",
            "--baud",
            "9600",
            "--data-bits",
            "7",
            "--stop-bits",
            "2",
            "--parity",
            "even",
            "--flow-control",
            "hardware",
        ]);
        match cli.command {
            Commands::Sessions(args) => match args.action {
                Some(SessionsAction::Create(c)) => {
                    assert_eq!(c.kind, "serial");
                    assert_eq!(c.port.as_deref(), Some("/dev/ttyUSB3"));
                    assert_eq!(c.baud, 9600);
                    assert_eq!(c.data_bits, 7);
                    assert_eq!(c.stop_bits.as_u8(), 2);
                    assert_eq!(c.parity.to_string(), "even");
                    assert_eq!(c.flow_control, "hardware");
                }
                _ => panic!("Expected Create"),
            },
            _ => panic!("Expected Sessions command"),
        }
    }

    #[test]
    fn test_cli_parsing_sessions_create_defaults_serial_kind() {
        // With no --kind, the command should still parse (default=serial).
        let cli = Cli::parse_from(["bothwire", "sessions", "create", "--port", "/dev/ttyS0"]);
        match cli.command {
            Commands::Sessions(args) => match args.action {
                Some(SessionsAction::Create(c)) => {
                    assert_eq!(c.kind, "serial");
                    assert_eq!(c.port.as_deref(), Some("/dev/ttyS0"));
                    assert_eq!(c.baud, 115200);
                }
                _ => panic!("Expected Create"),
            },
            _ => panic!("Expected Sessions command"),
        }
    }

    #[test]
    fn test_cli_parsing_sessions_close() {
        let cli = Cli::parse_from(["bothwire", "sessions", "close", "sid-1"]);
        match cli.command {
            Commands::Sessions(args) => match args.action {
                Some(SessionsAction::Close(c)) => assert_eq!(c.session, "sid-1"),
                _ => panic!("Expected Close"),
            },
            _ => panic!("Expected Sessions command"),
        }
    }

    #[test]
    fn test_cli_parsing_sessions_select() {
        let cli = Cli::parse_from(["bothwire", "sessions", "select", "sid-2"]);
        match cli.command {
            Commands::Sessions(args) => match args.action {
                Some(SessionsAction::Select(s)) => assert_eq!(s.session_id, "sid-2"),
                _ => panic!("Expected Select"),
            },
            _ => panic!("Expected Sessions command"),
        }
    }

    // ── Profiles command parsing ───────────────────────────────────────────

    #[test]
    fn test_cli_parsing_profiles_default_list() {
        let cli = Cli::parse_from(["bothwire", "profiles"]);
        match cli.command {
            Commands::Profiles(args) => {
                assert!(args.action.is_none());
                assert!(!args.json);
            }
            _ => panic!("Expected Profiles command"),
        }
    }

    #[test]
    fn test_cli_parsing_profiles_list_json() {
        let cli = Cli::parse_from(["bothwire", "profiles", "list", "--json"]);
        match cli.command {
            Commands::Profiles(args) => {
                assert!(matches!(args.action, Some(ProfilesAction::List)));
                assert!(args.json);
            }
            _ => panic!("Expected Profiles command"),
        }
    }

    #[test]
    fn test_cli_parsing_profiles_connect() {
        let cli = Cli::parse_from(["bothwire", "profiles", "connect", "Arduino"]);
        match cli.command {
            Commands::Profiles(args) => match args.action {
                Some(ProfilesAction::Connect(c)) => assert_eq!(c.name, "Arduino"),
                _ => panic!("Expected Connect"),
            },
            _ => panic!("Expected Profiles command"),
        }
    }

    #[test]
    fn test_cli_parsing_profiles_delete() {
        let cli = Cli::parse_from(["bothwire", "profiles", "delete", "abc"]);
        match cli.command {
            Commands::Profiles(args) => match args.action {
                Some(ProfilesAction::Delete(d)) => assert_eq!(d.id, "abc"),
                _ => panic!("Expected Delete"),
            },
            _ => panic!("Expected Profiles command"),
        }
    }

    // ── App socket helper ──────────────────────────────────────────────────

    #[test]
    fn test_app_socket_path_constant() {
        assert_eq!(app_socket_path(), ipc::app_socket_path());
        assert!(app_socket_path().contains("bothwire-app"));
    }

    // ── Completions command parsing ───────────────────────────────────────

    #[test]
    fn test_cli_parsing_completions_bash() {
        let cli = Cli::parse_from(["bothwire", "completions", "bash"]);
        match cli.command {
            Commands::Completions(args) => assert!(matches!(args.shell, Shell::Bash)),
            _ => panic!("Expected Completions command"),
        }
    }

    #[test]
    fn test_cli_parsing_completions_zsh() {
        let cli = Cli::parse_from(["bothwire", "completions", "zsh"]);
        match cli.command {
            Commands::Completions(args) => assert!(matches!(args.shell, Shell::Zsh)),
            _ => panic!("Expected Completions command"),
        }
    }

    #[test]
    fn test_cli_parsing_completions_fish() {
        let cli = Cli::parse_from(["bothwire", "completions", "fish"]);
        match cli.command {
            Commands::Completions(args) => assert!(matches!(args.shell, Shell::Fish)),
            _ => panic!("Expected Completions command"),
        }
    }

    #[test]
    fn test_cli_parsing_completions_powershell() {
        let cli = Cli::parse_from(["bothwire", "completions", "powershell"]);
        match cli.command {
            Commands::Completions(args) => assert!(matches!(args.shell, Shell::PowerShell)),
            _ => panic!("Expected Completions command"),
        }
    }

    #[test]
    fn test_cli_parsing_completions_elvish() {
        let cli = Cli::parse_from(["bothwire", "completions", "elvish"]);
        match cli.command {
            Commands::Completions(args) => assert!(matches!(args.shell, Shell::Elvish)),
            _ => panic!("Expected Completions command"),
        }
    }

    #[test]
    fn test_cli_parsing_completions_requires_shell() {
        let result = Cli::try_parse_from(["bothwire", "completions"]);
        assert!(result.is_err());
    }

    #[test]
    fn test_cli_parsing_completions_rejects_invalid_shell() {
        let result = Cli::try_parse_from(["bothwire", "completions", "cmd"]);
        assert!(result.is_err());
    }

    #[test]
    fn test_completions_actually_generates_script() {
        // Sanity: calling clap_complete::generate() should produce non-empty output.
        let mut cmd = Cli::command();
        let mut buf: Vec<u8> = Vec::new();
        generate(Shell::Bash, &mut cmd, "bothwire", &mut buf);
        let script = String::from_utf8(buf).unwrap();
        assert!(!script.is_empty());
        assert!(script.contains("bothwire"));
    }

    // ── --json audit: commands that previously lacked --json ───────────────

    #[test]
    fn test_cli_parsing_send_json() {
        let cli = Cli::parse_from(["bothwire", "send", "hello", "--json"]);
        match cli.command {
            Commands::Send(args) => assert!(args.json),
            _ => panic!("Expected Send command"),
        }
    }

    #[test]
    fn test_cli_parsing_hex_clear_json() {
        let cli = Cli::parse_from(["bothwire", "hex", "clear", "--json"]);
        match cli.command {
            Commands::Hex(args) => match args.action {
                HexAction::Clear(c) => assert!(c.json),
                _ => panic!("Expected Clear"),
            },
            _ => panic!("Expected Hex command"),
        }
    }

    #[test]
    fn test_cli_parsing_decoders_enable_json() {
        let cli = Cli::parse_from(["bothwire", "decoders", "enable", "nmea", "--json"]);
        match cli.command {
            Commands::Decoders(args) => match args.action {
                DecodersAction::Enable(t) => {
                    assert_eq!(t.id, "nmea");
                    assert!(t.json);
                }
                _ => panic!("Expected Enable"),
            },
            _ => panic!("Expected Decoders command"),
        }
    }

    #[test]
    fn test_cli_parsing_decoders_disable_json() {
        let cli = Cli::parse_from(["bothwire", "decoders", "disable", "nmea", "--json"]);
        match cli.command {
            Commands::Decoders(args) => match args.action {
                DecodersAction::Disable(t) => {
                    assert_eq!(t.id, "nmea");
                    assert!(t.json);
                }
                _ => panic!("Expected Disable"),
            },
            _ => panic!("Expected Decoders command"),
        }
    }

    #[test]
    fn test_cli_parsing_settings_show_json() {
        // settings has a global --json flag — accept it on show.
        let cli = Cli::parse_from(["bothwire", "settings", "show", "--json"]);
        match cli.command {
            Commands::Settings(args) => {
                assert!(args.json);
                assert!(matches!(args.action, SettingsAction::Show));
            }
            _ => panic!("Expected Settings command"),
        }
    }

    #[test]
    fn test_cli_parsing_settings_set_json() {
        let cli = Cli::parse_from([
            "bothwire",
            "settings",
            "set",
            "default_baud",
            "9600",
            "--json",
        ]);
        match cli.command {
            Commands::Settings(args) => {
                assert!(args.json);
                assert!(matches!(args.action, SettingsAction::Set(_)));
            }
            _ => panic!("Expected Settings command"),
        }
    }

    #[test]
    fn test_cli_parsing_settings_reset_json() {
        let cli = Cli::parse_from(["bothwire", "settings", "reset", "--json"]);
        match cli.command {
            Commands::Settings(args) => {
                assert!(args.json);
                assert!(matches!(args.action, SettingsAction::Reset));
            }
            _ => panic!("Expected Settings command"),
        }
    }

    #[test]
    fn test_cli_parsing_settings_path_json() {
        let cli = Cli::parse_from(["bothwire", "settings", "path", "--json"]);
        match cli.command {
            Commands::Settings(args) => {
                assert!(args.json);
                assert!(matches!(args.action, SettingsAction::Path));
            }
            _ => panic!("Expected Settings command"),
        }
    }

    #[test]
    fn test_cli_parsing_router_stop_json() {
        let cli = Cli::parse_from(["bothwire", "router", "stop", "--json"]);
        match cli.command {
            Commands::Router(args) => {
                assert!(args.json);
                assert!(matches!(args.action, RouterAction::Stop));
            }
            _ => panic!("Expected Router command"),
        }
    }

    #[test]
    fn test_cli_parsing_router_clear_json() {
        let cli = Cli::parse_from(["bothwire", "router", "clear", "--json"]);
        match cli.command {
            Commands::Router(args) => {
                assert!(args.json);
                assert!(matches!(args.action, RouterAction::Clear));
            }
            _ => panic!("Expected Router command"),
        }
    }

    #[test]
    fn test_cli_parsing_router_pause_json() {
        let cli = Cli::parse_from(["bothwire", "router", "pause", "--json"]);
        match cli.command {
            Commands::Router(args) => {
                assert!(args.json);
                assert!(matches!(args.action, RouterAction::Pause));
            }
            _ => panic!("Expected Router command"),
        }
    }

    // ── Modbus CLI parsing ─────────────────────────────────────────────────

    #[test]
    fn test_modbus_read_holding_rtu_parses() {
        let cli = Cli::parse_from([
            "bothwire",
            "modbus",
            "read-holding",
            "100",
            "--count",
            "5",
            "--rtu",
            "/dev/ttyUSB0",
            "--baud",
            "9600",
            "--unit",
            "7",
        ]);
        match cli.command {
            Commands::Modbus(ma) => match ma.action {
                ModbusAction::ReadHolding(args) => {
                    assert_eq!(args.address, 100);
                    assert_eq!(args.count, 5);
                    assert_eq!(args.transport.rtu.as_deref(), Some("/dev/ttyUSB0"));
                    assert_eq!(args.transport.tcp, None);
                    assert_eq!(args.transport.baud, 9600);
                    assert_eq!(args.transport.unit, 7);
                }
                _ => panic!("Expected ReadHolding"),
            },
            _ => panic!("Expected Modbus"),
        }
    }

    #[test]
    fn test_modbus_read_input_tcp_defaults() {
        let cli = Cli::parse_from([
            "bothwire",
            "modbus",
            "read-input",
            "40001",
            "--tcp",
            "192.168.1.10",
        ]);
        match cli.command {
            Commands::Modbus(ma) => match ma.action {
                ModbusAction::ReadInput(args) => {
                    assert_eq!(args.address, 40001);
                    assert_eq!(args.count, 1); // default
                    assert_eq!(args.transport.tcp.as_deref(), Some("192.168.1.10"));
                    assert_eq!(args.transport.unit, 1); // default
                    assert_eq!(args.transport.timeout, 1000); // default
                }
                _ => panic!("Expected ReadInput"),
            },
            _ => panic!("Expected Modbus"),
        }
    }

    #[test]
    fn test_modbus_read_coils_json_flag() {
        let cli = Cli::parse_from([
            "bothwire",
            "modbus",
            "read-coils",
            "0",
            "--count",
            "8",
            "--tcp",
            "localhost",
            "--json",
        ]);
        match cli.command {
            Commands::Modbus(ma) => match ma.action {
                ModbusAction::ReadCoils(args) => {
                    assert!(args.transport.json);
                    assert_eq!(args.count, 8);
                }
                _ => panic!("Expected ReadCoils"),
            },
            _ => panic!("Expected Modbus"),
        }
    }

    #[test]
    fn test_modbus_read_discrete_parses() {
        let cli = Cli::parse_from([
            "bothwire",
            "modbus",
            "read-discrete",
            "50",
            "--tcp",
            "10.0.0.1:5020",
        ]);
        match cli.command {
            Commands::Modbus(ma) => match ma.action {
                ModbusAction::ReadDiscrete(args) => {
                    assert_eq!(args.address, 50);
                    assert_eq!(args.transport.tcp.as_deref(), Some("10.0.0.1:5020"));
                }
                _ => panic!("Expected ReadDiscrete"),
            },
            _ => panic!("Expected Modbus"),
        }
    }

    #[test]
    fn test_modbus_write_register_parses_hex_value() {
        let cli = Cli::parse_from([
            "bothwire",
            "modbus",
            "write-register",
            "100",
            "0xBEEF",
            "--rtu",
            "/dev/ttyUSB0",
        ]);
        match cli.command {
            Commands::Modbus(ma) => match ma.action {
                ModbusAction::WriteRegister(args) => {
                    assert_eq!(args.address, 100);
                    assert_eq!(args.value, "0xBEEF");
                    assert_eq!(parse_u16_literal(&args.value).unwrap(), 0xBEEF);
                }
                _ => panic!("Expected WriteRegister"),
            },
            _ => panic!("Expected Modbus"),
        }
    }

    #[test]
    fn test_modbus_write_coil_accepts_various_bool_literals() {
        for (input, expected) in [
            ("on", true),
            ("off", false),
            ("1", true),
            ("0", false),
            ("true", true),
            ("false", false),
            ("ON", true),
            ("OFF", false),
        ] {
            let cli = Cli::parse_from([
                "bothwire",
                "modbus",
                "write-coil",
                "5",
                input,
                "--rtu",
                "/dev/ttyUSB0",
            ]);
            match cli.command {
                Commands::Modbus(ma) => match ma.action {
                    ModbusAction::WriteCoil(args) => {
                        assert_eq!(
                            parse_bool_literal(&args.value).unwrap(),
                            expected,
                            "input {:?} should parse as {}",
                            input,
                            expected
                        );
                    }
                    _ => panic!("Expected WriteCoil"),
                },
                _ => panic!("Expected Modbus"),
            }
        }
    }

    #[test]
    fn test_modbus_write_registers_parses_comma_list() {
        let cli = Cli::parse_from([
            "bothwire",
            "modbus",
            "write-registers",
            "10",
            "1,2,3,0xAB,100",
            "--rtu",
            "/dev/ttyUSB0",
        ]);
        match cli.command {
            Commands::Modbus(ma) => match ma.action {
                ModbusAction::WriteRegisters(args) => {
                    let parsed = parse_u16_list(&args.values).unwrap();
                    assert_eq!(parsed, vec![1u16, 2, 3, 0xAB, 100]);
                }
                _ => panic!("Expected WriteRegisters"),
            },
            _ => panic!("Expected Modbus"),
        }
    }

    #[test]
    fn test_modbus_write_coils_parses_comma_list() {
        let cli = Cli::parse_from([
            "bothwire",
            "modbus",
            "write-coils",
            "0",
            "on,off,on,on",
            "--rtu",
            "/dev/ttyUSB0",
        ]);
        match cli.command {
            Commands::Modbus(ma) => match ma.action {
                ModbusAction::WriteCoils(args) => {
                    let parsed = parse_bool_list(&args.values).unwrap();
                    assert_eq!(parsed, vec![true, false, true, true]);
                }
                _ => panic!("Expected WriteCoils"),
            },
            _ => panic!("Expected Modbus"),
        }
    }

    #[test]
    fn test_modbus_read_exception_minimal() {
        let cli = Cli::parse_from([
            "bothwire",
            "modbus",
            "read-exception",
            "--rtu",
            "/dev/ttyUSB0",
        ]);
        match cli.command {
            Commands::Modbus(ma) => {
                assert!(matches!(ma.action, ModbusAction::ReadException(_)));
            }
            _ => panic!("Expected Modbus"),
        }
    }

    // ── Modbus poll CLI parsing ────────────────────────────────────────────

    #[test]
    fn test_modbus_poll_holding_rtu_parses() {
        let cli = Cli::parse_from([
            "bothwire",
            "modbus",
            "poll",
            "holding",
            "100",
            "--count",
            "4",
            "--interval-ms",
            "500",
            "--max-ticks",
            "10",
            "--rtu",
            "/dev/ttyUSB0",
            "--unit",
            "3",
        ]);
        match cli.command {
            Commands::Modbus(ma) => match ma.action {
                ModbusAction::Poll(args) => {
                    assert_eq!(args.kind, PollKind::Holding);
                    assert_eq!(args.address, 100);
                    assert_eq!(args.count, 4);
                    assert_eq!(args.interval_ms, 500);
                    assert_eq!(args.max_ticks, Some(10));
                    assert_eq!(args.transport.rtu.as_deref(), Some("/dev/ttyUSB0"));
                    assert_eq!(args.transport.unit, 3);
                }
                _ => panic!("Expected Poll"),
            },
            _ => panic!("Expected Modbus"),
        }
    }

    #[test]
    fn test_modbus_poll_input_tcp_defaults() {
        let cli = Cli::parse_from([
            "bothwire",
            "modbus",
            "poll",
            "input",
            "40001",
            "--tcp",
            "localhost",
        ]);
        match cli.command {
            Commands::Modbus(ma) => match ma.action {
                ModbusAction::Poll(args) => {
                    assert_eq!(args.kind, PollKind::Input);
                    assert_eq!(args.address, 40001);
                    assert_eq!(args.count, 1);
                    assert_eq!(args.interval_ms, 1000);
                    assert_eq!(args.max_ticks, None);
                    assert_eq!(args.transport.tcp.as_deref(), Some("localhost"));
                }
                _ => panic!("Expected Poll"),
            },
            _ => panic!("Expected Modbus"),
        }
    }

    #[test]
    fn test_modbus_poll_coils_accepts_all_kinds() {
        for (name, expected) in [
            ("holding", PollKind::Holding),
            ("input", PollKind::Input),
            ("coils", PollKind::Coils),
            ("discrete", PollKind::Discrete),
        ] {
            let cli = Cli::parse_from([
                "bothwire",
                "modbus",
                "poll",
                name,
                "0",
                "--tcp",
                "127.0.0.1",
            ]);
            match cli.command {
                Commands::Modbus(ma) => match ma.action {
                    ModbusAction::Poll(args) => {
                        assert_eq!(args.kind, expected, "kind name {:?}", name);
                    }
                    _ => panic!("Expected Poll for {:?}", name),
                },
                _ => panic!("Expected Modbus for {:?}", name),
            }
        }
    }

    #[test]
    fn test_modbus_poll_rejects_unknown_kind() {
        let result = Cli::try_parse_from([
            "bothwire",
            "modbus",
            "poll",
            "registers",
            "0",
            "--tcp",
            "localhost",
        ]);
        assert!(result.is_err(), "unknown kind 'registers' must be rejected");
    }

    #[test]
    fn test_modbus_poll_requires_transport_flag() {
        let result = Cli::try_parse_from(["bothwire", "modbus", "poll", "holding", "100"]);
        assert!(result.is_err(), "poll without --rtu/--tcp must be rejected");
    }

    #[test]
    fn test_modbus_poll_json_flag_flows_through() {
        let cli = Cli::parse_from([
            "bothwire",
            "modbus",
            "poll",
            "coils",
            "0",
            "--count",
            "8",
            "--tcp",
            "localhost",
            "--json",
        ]);
        match cli.command {
            Commands::Modbus(ma) => match ma.action {
                ModbusAction::Poll(args) => {
                    assert!(args.transport.json);
                    assert_eq!(args.kind, PollKind::Coils);
                    assert_eq!(args.count, 8);
                }
                _ => panic!("Expected Poll"),
            },
            _ => panic!("Expected Modbus"),
        }
    }

    #[test]
    fn test_modbus_poll_kind_label_matches_read_labels() {
        // The JSON "function" field should be identical to the labels used by
        // the one-shot read subcommands so downstream consumers can match.
        assert_eq!(
            poll_kind_label(PollKind::Holding),
            "FC03 Read Holding Registers"
        );
        assert_eq!(
            poll_kind_label(PollKind::Input),
            "FC04 Read Input Registers"
        );
        assert_eq!(poll_kind_label(PollKind::Coils), "FC01 Read Coils");
        assert_eq!(
            poll_kind_label(PollKind::Discrete),
            "FC02 Read Discrete Inputs"
        );
    }

    #[test]
    fn test_modbus_requires_transport_flag() {
        // Neither --rtu nor --tcp — must reject.
        let result = Cli::try_parse_from(["bothwire", "modbus", "read-holding", "100"]);
        assert!(result.is_err(), "expected rejection without transport flag");
    }

    #[test]
    fn test_modbus_rejects_both_transports() {
        // --rtu and --tcp are mutually exclusive.
        let result = Cli::try_parse_from([
            "bothwire",
            "modbus",
            "read-holding",
            "100",
            "--rtu",
            "/dev/ttyUSB0",
            "--tcp",
            "localhost",
        ]);
        assert!(
            result.is_err(),
            "expected rejection when both --rtu and --tcp set"
        );
    }

    #[test]
    fn test_modbus_read_holding_tcp_tunnel_parses() {
        let cli = Cli::parse_from([
            "bothwire",
            "modbus",
            "read-holding",
            "100",
            "--count",
            "5",
            "--tcp-tunnel",
            "10.0.0.5:4001",
            "--unit",
            "3",
        ]);
        match cli.command {
            Commands::Modbus(ma) => match ma.action {
                ModbusAction::ReadHolding(args) => {
                    assert_eq!(args.address, 100);
                    assert_eq!(args.count, 5);
                    assert_eq!(args.transport.rtu, None);
                    assert_eq!(args.transport.tcp, None);
                    assert_eq!(args.transport.tcp_tunnel.as_deref(), Some("10.0.0.5:4001"));
                    assert_eq!(args.transport.unit, 3);
                }
                _ => panic!("Expected ReadHolding"),
            },
            _ => panic!("Expected Modbus"),
        }
    }

    #[test]
    fn test_modbus_rejects_rtu_plus_tcp_tunnel() {
        let result = Cli::try_parse_from([
            "bothwire",
            "modbus",
            "read-holding",
            "100",
            "--rtu",
            "/dev/ttyUSB0",
            "--tcp-tunnel",
            "10.0.0.5:4001",
        ]);
        assert!(
            result.is_err(),
            "expected rejection when --rtu and --tcp-tunnel both set"
        );
    }

    #[test]
    fn test_modbus_rejects_tcp_plus_tcp_tunnel() {
        let result = Cli::try_parse_from([
            "bothwire",
            "modbus",
            "read-holding",
            "100",
            "--tcp",
            "localhost",
            "--tcp-tunnel",
            "10.0.0.5:4001",
        ]);
        assert!(
            result.is_err(),
            "expected rejection when --tcp and --tcp-tunnel both set"
        );
    }

    #[test]
    fn test_modbus_poll_accepts_tcp_tunnel() {
        let cli = Cli::parse_from([
            "bothwire",
            "modbus",
            "poll",
            "holding",
            "0",
            "--tcp-tunnel",
            "gateway.local:4001",
            "--interval-ms",
            "250",
        ]);
        match cli.command {
            Commands::Modbus(ma) => match ma.action {
                ModbusAction::Poll(args) => {
                    assert_eq!(
                        args.transport.tcp_tunnel.as_deref(),
                        Some("gateway.local:4001"),
                    );
                    assert_eq!(args.interval_ms, 250);
                }
                _ => panic!("Expected Poll"),
            },
            _ => panic!("Expected Modbus"),
        }
    }

    // ── Modbus serve CLI parsing ───────────────────────────────────────────

    #[test]
    fn test_modbus_serve_defaults() {
        let cli = Cli::parse_from(["bothwire", "modbus", "serve"]);
        match cli.command {
            Commands::Modbus(ma) => match ma.action {
                ModbusAction::Serve(args) => {
                    assert_eq!(args.bind, "127.0.0.1:1502");
                    assert!(!args.log_requests);
                    assert!(!args.json);
                    assert!(args.seed_holding.is_empty());
                    assert!(args.seed_input.is_empty());
                    assert!(args.seed_coils.is_empty());
                    assert!(args.seed_discrete.is_empty());
                }
                _ => panic!("Expected Serve"),
            },
            _ => panic!("Expected Modbus"),
        }
    }

    #[test]
    fn test_modbus_serve_with_seeds_and_flags() {
        let cli = Cli::parse_from([
            "bothwire",
            "modbus",
            "serve",
            "--bind",
            "0.0.0.0:15020",
            "--log-requests",
            "--seed-holding",
            "0=100,200,300",
            "--seed-holding",
            "10=0x1234",
            "--seed-input",
            "0=11,22",
            "--seed-coils",
            "5=on,off,on",
            "--seed-discrete",
            "2=1,0,1,0",
            "--json",
        ]);
        match cli.command {
            Commands::Modbus(ma) => match ma.action {
                ModbusAction::Serve(args) => {
                    assert_eq!(args.bind, "0.0.0.0:15020");
                    assert!(args.log_requests);
                    assert!(args.json);
                    assert_eq!(args.seed_holding.len(), 2);
                    assert_eq!(args.seed_input, vec!["0=11,22".to_string()]);
                    assert_eq!(args.seed_coils, vec!["5=on,off,on".to_string()]);
                    assert_eq!(args.seed_discrete, vec!["2=1,0,1,0".to_string()]);
                }
                _ => panic!("Expected Serve"),
            },
            _ => panic!("Expected Modbus"),
        }
    }

    #[test]
    fn test_parse_seed_directive_registers() {
        let (addr, vals) = parse_seed_directive("100=1,2,0x3", parse_u16_literal).unwrap();
        assert_eq!(addr, 100);
        assert_eq!(vals, vec![1u16, 2, 3]);
    }

    #[test]
    fn test_parse_seed_directive_coils() {
        let (addr, vals) = parse_seed_directive("5=on,off,true,0", parse_bool_literal).unwrap();
        assert_eq!(addr, 5);
        assert_eq!(vals, vec![true, false, true, false]);
    }

    #[test]
    fn test_parse_seed_directive_without_equals_errors() {
        let err = parse_seed_directive("no-equals-here", parse_u16_literal)
            .expect_err("missing `=` must error");
        assert!(err.contains("ADDR=VALUES"), "bad message: {}", err);
    }

    #[test]
    fn test_parse_seed_directive_empty_values_errors() {
        let err =
            parse_seed_directive("0=", parse_u16_literal).expect_err("empty values must error");
        assert!(
            err.contains("at least one value required"),
            "bad message: {}",
            err
        );
    }

    #[test]
    fn test_apply_seeds_populates_table() {
        let table = DataTable::new();
        let args = ModbusServeArgs {
            bind: "127.0.0.1:0".into(),
            log_requests: false,
            seed_holding: vec!["0=100,200,300".into(), "10=0xBEEF".into()],
            seed_input: vec!["0=11,22,33".into()],
            seed_coils: vec!["5=on,off,on".into()],
            seed_discrete: vec!["2=1,0,1".into()],
            json: false,
        };
        apply_seeds(&table, &args).expect("seeds should apply");
        assert_eq!(table.read_holding(0, 3).unwrap(), vec![100, 200, 300]);
        assert_eq!(table.read_holding(10, 1).unwrap(), vec![0xBEEF]);
        assert_eq!(table.read_input(0, 3).unwrap(), vec![11, 22, 33]);
        assert_eq!(table.read_coils(5, 3).unwrap(), vec![true, false, true]);
        assert_eq!(table.read_discrete(2, 3).unwrap(), vec![true, false, true]);
    }

    #[test]
    fn test_bytes_to_hex_upper_formats_as_space_separated_upper() {
        assert_eq!(bytes_to_hex_upper(&[0xDE, 0xAD, 0xBE, 0xEF]), "DE AD BE EF");
        assert_eq!(bytes_to_hex_upper(&[0x01]), "01");
        assert_eq!(bytes_to_hex_upper(&[]), "");
    }

    // ── Modbus helper parsers ──────────────────────────────────────────────

    #[test]
    fn test_parse_u16_literal_decimal() {
        assert_eq!(parse_u16_literal("0").unwrap(), 0);
        assert_eq!(parse_u16_literal("65535").unwrap(), 65535);
        assert_eq!(parse_u16_literal("  42 ").unwrap(), 42);
    }

    #[test]
    fn test_parse_u16_literal_hex() {
        assert_eq!(parse_u16_literal("0x0000").unwrap(), 0);
        assert_eq!(parse_u16_literal("0xFFFF").unwrap(), 0xFFFF);
        assert_eq!(parse_u16_literal("0XABCD").unwrap(), 0xABCD);
    }

    #[test]
    fn test_parse_u16_literal_rejects_garbage() {
        assert!(parse_u16_literal("notanumber").is_err());
        assert!(parse_u16_literal("65536").is_err());
        assert!(parse_u16_literal("0xZZZZ").is_err());
    }

    #[test]
    fn test_parse_bool_literal_rejects_garbage() {
        assert!(parse_bool_literal("maybe").is_err());
        assert!(parse_bool_literal("2").is_err());
    }

    #[test]
    fn test_parse_tcp_endpoint_with_port() {
        assert_eq!(
            parse_tcp_endpoint("192.168.1.10:5020"),
            ("192.168.1.10".to_string(), 5020)
        );
    }

    #[test]
    fn test_parse_tcp_endpoint_default_port() {
        assert_eq!(
            parse_tcp_endpoint("plc.local"),
            ("plc.local".to_string(), 502)
        );
    }

    #[test]
    fn test_parse_tcp_endpoint_ipv6_with_brackets_and_port() {
        assert_eq!(parse_tcp_endpoint("[::1]:5020"), ("::1".to_string(), 5020));
    }

    #[test]
    fn test_parse_u16_list_handles_mixed_formats() {
        assert_eq!(
            parse_u16_list("1,0x02, 3,0xFF").unwrap(),
            vec![1u16, 2, 3, 255]
        );
    }

    #[test]
    fn test_parse_u16_list_empty_rejects_on_bad_element() {
        assert!(parse_u16_list("1,notanum,3").is_err());
    }

    #[test]
    fn test_parse_bool_list_strips_whitespace() {
        assert_eq!(
            parse_bool_list("on, off, on").unwrap(),
            vec![true, false, true]
        );
    }
}

/// `docs/bothwire.1` and the Python examples against the parser (gh #423). The
/// top of the man page says how it has to be laid out for this.
#[cfg(test)]
mod documentation {
    use super::*;
    use clap::Command;
    use std::collections::{BTreeMap, BTreeSet};

    const PAGE: &str = include_str!("../../../../docs/bothwire.1");
    const CONNECTION: &str = ".SS Modbus connection";

    type Names = BTreeSet<String>;

    /// The lines below a heading, up to the next one, without roff escapes.
    fn below(heading: &str) -> Vec<String> {
        PAGE.lines()
            .skip_while(|l| *l != heading)
            .skip(1)
            .take_while(|l| !l.starts_with(".SH") && !l.starts_with(".SS"))
            .map(|l| {
                l.replace("\\-", "-")
                    .replace("\\fI", "")
                    .replace("\\fR", "")
            })
            .collect()
    }

    /// Every `-x` and `--long` in a text.
    fn options_in(text: &str) -> Names {
        text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .filter(|w| {
                w.starts_with('-') && w.contains(|c: char| c.is_ascii_alphabetic()) && *w != "-"
            })
            .map(str::to_string)
            .collect()
    }

    /// What a heading's `.TP` tags name: options, and other words.
    fn tags(heading: &str) -> (Names, Names) {
        let lines = below(heading);
        let (mut options, mut words) = (Names::new(), Names::new());
        for pair in lines.windows(2).filter(|p| p[0] == ".TP") {
            let tag = pair[1].split_once(' ').map_or("", |(_, tag)| tag);
            if tag.starts_with('-') {
                options.extend(options_in(tag));
            } else {
                words.extend(tag.split(", ").map(str::to_string));
            }
        }
        (options, words)
    }

    /// The synopsis lines below a heading: each command with its long options.
    fn synopses(heading: &str) -> BTreeMap<String, Names> {
        let mut found: BTreeMap<String, Names> = BTreeMap::new();
        let mut command = String::new();
        for line in below(heading) {
            if line == ".PP" || line == ".TP" {
                break;
            }
            if let Some(name) = line.strip_prefix(".B bothwire ") {
                command = name.to_string();
                found.insert(command.clone(), Names::new());
            } else if let Some(options) = found.get_mut(&command) {
                options.extend(options_in(&line));
                if line.contains("CONNECTION") {
                    options.extend(long(&tags(CONNECTION).0));
                }
            }
        }
        found
    }

    fn long(names: &Names) -> Names {
        names
            .iter()
            .filter(|n| n.starts_with("--"))
            .cloned()
            .collect()
    }

    fn parser() -> Command {
        let mut command = with_settings(Cli::command(), &CliConfig::default());
        command.build(); // hands global options down
        command
    }

    fn subcommands(command: &Command) -> impl Iterator<Item = &Command> {
        command.get_subcommands().filter(|c| c.get_name() != "help")
    }

    /// Every command that does something, such as "hex dump", with its options.
    fn commands(command: &Command, path: &str, found: &mut BTreeMap<String, Names>) {
        if subcommands(command).next().is_some() {
            for sub in subcommands(command) {
                commands(sub, &format!("{path} {}", sub.get_name()), found);
            }
            return;
        }
        let options = command
            .get_arguments()
            .filter(|a| !matches!(a.get_id().as_str(), "help" | "version"))
            .flat_map(|a| {
                let short = a.get_short().map(|s| format!("-{s}"));
                short
                    .into_iter()
                    .chain(a.get_long().map(|l| format!("--{l}")))
            })
            .collect();
        found.insert(path.to_string(), options);
    }

    fn commands_of(command: &Command) -> BTreeMap<String, Names> {
        let mut found = BTreeMap::new();
        commands(command, command.get_name(), &mut found);
        found
    }

    #[test]
    fn man_page_has_a_section_for_every_command_and_no_other() {
        let parser = parser();
        let mut expected: Names = subcommands(&parser)
            .map(|c| format!(".SS {}", c.get_name()))
            .collect();
        expected.insert(CONNECTION.to_string());
        let headings: Names = PAGE
            .lines()
            .filter(|l| l.starts_with(".SS "))
            .map(str::to_string)
            .collect();
        assert_eq!(headings, expected);
    }

    #[test]
    fn man_page_shows_every_subcommand_with_exactly_its_options() {
        for command in subcommands(&parser()) {
            let expected: BTreeMap<_, _> = commands_of(command)
                .into_iter()
                .map(|(name, options)| (name, long(&options)))
                .collect();
            let heading = format!(".SS {}", command.get_name());
            assert_eq!(synopses(&heading), expected, "synopsis under {heading}");
        }
    }

    #[test]
    fn man_page_describes_every_option_and_subcommand() {
        // Described once for all commands, under OPTIONS.
        let (common, _) = tags(".SH OPTIONS");
        for command in subcommands(&parser()) {
            let heading = format!(".SS {}", command.get_name());
            let (mut options, words) = tags(&heading);
            if command.get_name() == "modbus" {
                options.extend(tags(CONNECTION).0);
            }
            let expected: Names = commands_of(command)
                .into_values()
                .flatten()
                .filter(|o| !common.contains(o))
                .collect();
            assert_eq!(options, expected, "options described under {heading}");
            let expected: Names = subcommands(command)
                .map(|c| c.get_name().to_string())
                .collect();
            assert_eq!(words, expected, "subcommands described under {heading}");
        }
    }

    #[test]
    fn man_page_mentions_no_option_that_does_not_exist() {
        let mut known: Names = commands_of(&parser()).into_values().flatten().collect();
        known.extend(["-h", "--help", "-V", "--version"].map(str::to_string));
        let page = PAGE.replace("\\-", "-");
        let body = page.split_once(".SH NAME").expect("a NAME section").1;
        let unknown: Vec<_> = options_in(body).difference(&known).cloned().collect();
        assert!(unknown.is_empty(), "not options of bothwire: {unknown:?}");
    }

    #[test]
    fn man_page_lists_exactly_the_settings() {
        let settings = serde_json::to_value(CliConfig::default()).unwrap();
        let expected: Names = settings.as_object().unwrap().keys().cloned().collect();
        assert_eq!(tags(".SH SETTINGS").1, expected);
    }

    /// The page and the help once named a decoder "nmea", which does not exist.
    #[test]
    fn named_decoders_exist() {
        let engine = DecoderEngine::with_defaults();
        let built_in: Names = engine.list().into_iter().map(|d| d.id).collect();

        let section = below(".SS decoders");
        let line = section.iter().find(|l| l.starts_with("at-commands, "));
        let named: Names = line
            .expect("a line with the built-in decoders")
            .split(", ")
            .map(str::to_string)
            .collect();
        assert_eq!(named, built_in);

        let parser = parser();
        let enable = parser
            .find_subcommand("decoders")
            .and_then(|c| c.find_subcommand("enable"));
        let id = enable.unwrap().get_positionals().next().unwrap();
        let help = id.get_help().unwrap().to_string();
        let named: Names = help
            .split('"')
            .skip(1)
            .step_by(2)
            .map(str::to_string)
            .collect();
        assert!(!named.is_empty() && named.is_subset(&built_in), "{help}");
    }

    /// Parses each line of `text` that is a bothwire command, and counts them. None
    /// of them quotes a space.
    fn assert_commands_parse(place: &str, text: &str) -> usize {
        let commands = text.lines().map(str::trim);
        let mut count = 0;
        for command in commands.filter(|l| l.starts_with("bothwire ")) {
            let words = command.trim_end_matches(" &").split(' ');
            if let Err(e) = Cli::try_parse_from(words) {
                panic!("{place}: {command}: {e}");
            }
            count += 1;
        }
        count
    }

    #[test]
    fn man_page_examples_parse() {
        let examples = below(".SH EXAMPLES").join("\n");
        assert!(assert_commands_parse("bothwire.1", &examples) > 0);
    }

    /// Two examples once told people to use options that never existed.
    #[test]
    fn commands_in_the_python_examples_parse() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../python/examples");
        let mut count = 0;
        for entry in std::fs::read_dir(dir).expect("python/examples") {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "py") {
                let text = std::fs::read_to_string(&path).unwrap();
                count += assert_commands_parse(&path.display().to_string(), &text);
            }
        }
        assert!(count > 0);
    }
}

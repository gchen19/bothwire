use crate::config_file::{ConfigFile, Problem};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// A user-configurable hex-byte coloring rule.
///
/// Covers both per-value and per-range coloring with a single model: a single
/// byte value is just a range where `start == end`. Bounds are inclusive and
/// order-independent (`start` may be greater than `end`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct HexColorRule {
    /// Inclusive lower bound of the byte range (0..=255).
    pub start: u8,
    /// Inclusive upper bound of the byte range (0..=255).
    pub end: u8,
    /// CSS hex color string applied to matching bytes, e.g. "#FF8800".
    pub color: String,
    /// Optional human-readable label (e.g. "STX", "ACK").
    #[serde(default)]
    pub label: String,
}

impl HexColorRule {
    /// Normalized inclusive bounds `(lo, hi)` regardless of the stored order.
    fn bounds(&self) -> (u8, u8) {
        if self.start <= self.end {
            (self.start, self.end)
        } else {
            (self.end, self.start)
        }
    }

    /// Whether `byte` falls within this rule's inclusive range.
    pub fn matches(&self, byte: u8) -> bool {
        let (lo, hi) = self.bounds();
        byte >= lo && byte <= hi
    }

    /// Range width (0 for a single-value rule). Narrower rules are more specific.
    pub fn width(&self) -> u16 {
        let (lo, hi) = self.bounds();
        (hi - lo) as u16
    }
}

/// One entry in the home screen's recent-connections list (gh #240).
///
/// Enough to *reopen* the connection without the dialog, which is the whole
/// point: reconnecting to the device you were just using cost seven interactions
/// before this. Shaped to mirror the frontend's `ConnectionConfig` so a click on
/// a recent hands the same object to the same connect path a dialog submit does
/// — a second, parallel connect path is how the two drift.
///
/// Every per-kind field is optional because one list holds serial, SSH, shell
/// and router entries; `kind` says which are meaningful.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RecentConnection {
    /// "serial" | "ssh" | "shell" | "router".
    pub kind: String,
    /// What the user sees, e.g. "/dev/ttyUSB0" or "pi@raspberrypi".
    pub label: String,
    // -- serial
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baud_rate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_bits: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_bits: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_control: Option<String>,
    // -- ssh
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity_file: Option<String>,
    // -- router
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port_a: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port_b: Option<String>,
    /// RFC 3339, UTC. Written by the frontend on a successful connect.
    #[serde(default)]
    pub last_used: String,
}

/// Longest the recents list may get. Ten is roughly a screen of them, and the
/// list is a shortcut rather than a history — an unbounded one grows the
/// settings file forever and buries the entry you actually wanted.
pub const MAX_RECENT_CONNECTIONS: usize = 10;

impl RecentConnection {
    /// The identity two entries are "the same connection" by.
    ///
    /// Deliberately excludes baud and framing: reopening the same port at a
    /// different speed should *update* the entry and move it to the front, not
    /// leave two rows for one device. Excludes the label too, so renaming what
    /// is shown never splits an entry in two.
    pub fn identity(&self) -> String {
        match self.kind.as_str() {
            "serial" => format!("serial:{}", self.port.as_deref().unwrap_or("")),
            "ssh" => format!(
                "ssh:{}@{}:{}",
                self.username.as_deref().unwrap_or(""),
                self.host.as_deref().unwrap_or(""),
                self.ssh_port.unwrap_or(22)
            ),
            "router" => format!(
                "router:{}|{}",
                self.port_a.as_deref().unwrap_or(""),
                self.port_b.as_deref().unwrap_or("")
            ),
            // A local shell has no target, so every one of them is the same
            // entry. Ten identical "Local Shell" rows would be noise.
            other => other.to_string(),
        }
    }
}

/// Resolve the color for `byte` against an ordered set of rules.
///
/// The narrowest matching rule wins, so an exact single-value rule takes
/// precedence over a broader range covering the same byte. Ties (equal width)
/// are broken by the earliest rule in the list. Returns `None` when no rule
/// matches, so callers fall back to the default palette.
pub fn resolve_hex_color(rules: &[HexColorRule], byte: u8) -> Option<&str> {
    rules
        .iter()
        .filter(|r| r.matches(byte))
        .min_by_key(|r| r.width())
        .map(|r| r.color.as_str())
}

/// Persistent application settings saved to ~/.config/bothwire/settings.json
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AppSettings {
    #[serde(default = "default_font_size")]
    pub font_size: u32,
    #[serde(default = "default_font_family")]
    pub font_family: String,
    #[serde(default = "default_line_ending")]
    pub line_ending: String,
    #[serde(default)]
    pub local_echo: bool,
    /// Echo outgoing TX bytes back into the terminal styled gray, so sent data is
    /// visually distinct from received data. Terminal-only: does not affect the
    /// hex view or session logger (mirrors the decoder ANSI-injection pattern).
    #[serde(default)]
    pub echo_tx_gray: bool,
    #[serde(default = "default_scrollback")]
    pub scrollback: u32,
    /// Legacy single-field theme setting: "system" | "light" | "dark".
    ///
    /// Superseded by `mode` + `theme_light` / `theme_dark` (gh #181), but still
    /// written on every save and still read on load, so downgrading to an older
    /// build does not silently lose the user's choice. Treat `mode` as
    /// authoritative; this field mirrors it.
    #[serde(default = "default_theme")]
    pub theme: String,
    /// Default auto-reconnect state for newly-opened serial sessions (gh #183).
    /// Off by default, matching the legacy SwiftUI app: silently reopening a
    /// port the user deliberately unplugged is worse than making them ask.
    #[serde(default)]
    pub auto_reconnect: bool,
    /// How the active theme is chosen: "system" (follow the OS), "light", or
    /// "dark". A *mode*, not a theme — it selects which of `theme_light` /
    /// `theme_dark` applies (gh #181).
    #[serde(default = "default_mode")]
    pub mode: String,
    /// Named theme used when the resolved appearance is light.
    #[serde(default = "default_theme_light")]
    pub theme_light: String,
    /// Named theme used when the resolved appearance is dark.
    #[serde(default = "default_theme_dark")]
    pub theme_dark: String,
    /// UI language code (BCP-47-ish, e.g. "en", "es"). Drives frontend i18n.
    #[serde(default = "default_language")]
    pub language: String,
    /// Sessions pane display mode: "expanded" (resizable list), "rail"
    /// (icon-only strip) or "hidden". Supersedes the legacy `show_sidebar`
    /// boolean, which is migrated on load (gh #192).
    #[serde(default = "default_sidebar_mode")]
    pub sidebar_mode: String,
    /// Width (px) of the expanded sessions pane, clamped to
    /// [`SIDEBAR_MIN_WIDTH`]..=[`SIDEBAR_MAX_WIDTH`] on load.
    #[serde(default = "default_sidebar_width")]
    pub sidebar_width: u32,
    /// Session list layout: "sidebar" (vertical list) or "tabs" (horizontal tab strip).
    #[serde(default = "default_layout")]
    pub layout: String,
    #[serde(default)]
    pub show_hex_view: bool,
    #[serde(default)]
    pub show_decoder: bool,
    #[serde(default)]
    pub show_script: bool,
    /// Activity panel visibility (gh #230) — who touched this session, and when.
    #[serde(default)]
    pub show_activity: bool,
    /// Width (px) of the **terminal** pane, left of the hex/decoder column
    /// (gh #238) — the first pane, matching `ResizableSplitter`'s own model so
    /// the stored number needs no reinterpretation. `0` means "unset, use the
    /// default half split"; the splitter clamps below its pane minimum, so 0
    /// can never actually render.
    #[serde(default)]
    pub terminal_pane_width: u32,
    /// Height (px) of the script panel (gh #238). Was localStorage-only, which
    /// is per-webview rather than per-user and out of reach of Reset to
    /// Defaults. `0` means unset.
    #[serde(default)]
    pub script_panel_height: u32,
    #[serde(default = "default_baud")]
    pub default_baud: u32,
    #[serde(default = "default_data_bits")]
    pub default_data_bits: u8,
    #[serde(default = "default_stop_bits")]
    pub default_stop_bits: u8,
    #[serde(default = "default_parity")]
    pub default_parity: String,
    #[serde(default = "default_flow_control")]
    pub default_flow_control: String,
    /// Last-opened folder for the script batch runner (None = not yet set).
    #[serde(default)]
    pub batch_folder_path: Option<String>,
    /// Batch default: stop running remaining scripts after a failure.
    #[serde(default = "default_true")]
    pub batch_stop_on_failure: bool,
    /// Batch default: inter-script delay in whole seconds.
    #[serde(default)]
    pub batch_delay_sec: u32,
    /// User-configurable hex-view byte coloring rules. Empty = use the default
    /// palette (printable=cyan, control=red, high=yellow).
    #[serde(default)]
    pub hex_color_rules: Vec<HexColorRule>,
    /// Recently-opened connections, most recent first (gh #240). Bounded to
    /// [`MAX_RECENT_CONNECTIONS`] and de-duplicated by
    /// [`RecentConnection::identity`] on every save, so neither a frontend bug
    /// nor a hand-edited file can grow it without limit.
    #[serde(default)]
    pub recent_connections: Vec<RecentConnection>,
    /// User-customizable keyboard shortcuts: action id -> canonical shortcut
    /// string (e.g. "Cmd+Shift+H"). An empty value means the action is unbound.
    /// Missing actions fall back to [`default_keybindings`] on the frontend.
    #[serde(default = "default_keybindings")]
    pub keybindings: BTreeMap<String, String>,
}

/// The default action -> shortcut table. Action ids are stable identifiers
/// shared with the frontend (`src/keybindings.ts`); the canonical shortcut
/// string format is modifiers in fixed order (Cmd, Ctrl, Alt, Shift) joined by
/// "+" followed by the key, e.g. "Cmd+Shift+H", "Ctrl+1", "Cmd+]".
///
/// Defaults are derived from `docs/design/keyboard-shortcut-customization.md`, which
/// favours the safest macOS modifier ranges (Cmd+Shift+letter) and reserves
/// Ctrl+digit for macro slots. An empty string marks an action that ships
/// unbound but is still remappable.
/// Default keybindings, in **storage form**.
///
/// These are macOS-shaped (`Cmd` = `metaKey`) and are written into settings.json
/// on every platform. They are not what a Linux or Windows user gets: `Cmd` is
/// the Super/Windows key there, and the window manager claims it before the app
/// sees anything, so a `Cmd+…` binding can never fire. The frontend translates
/// at load — see `platformDefaultKeybindings` / `resolveKeybindings` in
/// `src/keybindings.ts` (gh #233). Keep this table and the `KEY_ACTIONS`
/// `default` column in step; the frontend's upgrade path keys off them being
/// identical.
pub const DEFAULT_KEYBINDINGS: &[(&str, &str)] = &[
    // Connection management
    ("new_connection", "Cmd+Shift+N"),
    ("close_session", "Cmd+W"),
    ("next_session", "Cmd+]"),
    ("prev_session", "Cmd+["),
    // Terminal & data
    ("send_break", "Cmd+B"),
    ("clear_terminal", "Cmd+Shift+X"),
    ("send_file", ""),
    ("cycle_line_ending", "Cmd+Shift+E"),
    ("toggle_dtr", "Cmd+Shift+T"),
    ("toggle_rts", "Cmd+Shift+Y"),
    // View panels
    ("toggle_hex", "Cmd+Shift+H"),
    ("toggle_decoder", "Cmd+Shift+D"),
    ("toggle_activity", "Cmd+Shift+A"),
    ("toggle_script", "Cmd+Shift+P"),
    ("toggle_sidebar", "Cmd+Shift+S"),
    ("open_settings", "Cmd+,"),
    // Logging
    ("toggle_logging", "Cmd+Shift+L"),
    // Macros
    ("open_macro_list", "Cmd+Shift+M"),
    ("run_macro_1", "Ctrl+1"),
    ("run_macro_2", "Ctrl+2"),
    ("run_macro_3", "Ctrl+3"),
    ("run_macro_4", "Ctrl+4"),
    ("run_macro_5", "Ctrl+5"),
    ("run_macro_6", "Ctrl+6"),
    ("run_macro_7", "Ctrl+7"),
    ("run_macro_8", "Ctrl+8"),
    ("run_macro_9", "Ctrl+9"),
];

fn default_keybindings() -> BTreeMap<String, String> {
    DEFAULT_KEYBINDINGS
        .iter()
        .map(|(id, sc)| (id.to_string(), sc.to_string()))
        .collect()
}

fn default_font_size() -> u32 {
    14
}
fn default_font_family() -> String {
    "JetBrains Mono".into()
}
fn default_line_ending() -> String {
    "cr_to_crlf".into()
}
fn default_scrollback() -> u32 {
    10000
}
fn default_theme() -> String {
    "dark".into()
}
fn default_mode() -> String {
    "dark".into()
}
fn default_theme_light() -> String {
    "light".into()
}
fn default_theme_dark() -> String {
    "dark".into()
}
fn default_language() -> String {
    "en".into()
}
fn default_true() -> bool {
    true
}
fn default_baud() -> u32 {
    115200
}
fn default_data_bits() -> u8 {
    8
}
fn default_stop_bits() -> u8 {
    1
}
fn default_parity() -> String {
    "none".into()
}
fn default_flow_control() -> String {
    "none".into()
}
fn default_layout() -> String {
    "sidebar".into()
}

/// Valid sessions-pane modes, mirrored by `SIDEBAR_MODES` in `src/components/Sidebar.tsx`.
pub const SIDEBAR_MODES: [&str; 3] = ["expanded", "rail", "hidden"];
pub const SIDEBAR_MIN_WIDTH: u32 = 160;
pub const SIDEBAR_MAX_WIDTH: u32 = 400;

fn default_sidebar_mode() -> String {
    "expanded".into()
}
fn default_sidebar_width() -> u32 {
    220
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            font_size: default_font_size(),
            font_family: default_font_family(),
            line_ending: default_line_ending(),
            local_echo: false,
            echo_tx_gray: false,
            scrollback: default_scrollback(),
            theme: default_theme(),
            auto_reconnect: false,
            mode: default_mode(),
            theme_light: default_theme_light(),
            theme_dark: default_theme_dark(),
            language: default_language(),
            sidebar_mode: default_sidebar_mode(),
            sidebar_width: default_sidebar_width(),
            layout: default_layout(),
            show_hex_view: false,
            show_decoder: false,
            show_activity: false,
            terminal_pane_width: 0,
            script_panel_height: 0,
            show_script: false,
            default_baud: default_baud(),
            default_data_bits: default_data_bits(),
            default_stop_bits: default_stop_bits(),
            default_parity: default_parity(),
            default_flow_control: default_flow_control(),
            batch_folder_path: None,
            batch_stop_on_failure: true,
            batch_delay_sec: 0,
            hex_color_rules: Vec::new(),
            recent_connections: Vec::new(),
            keybindings: default_keybindings(),
        }
    }
}

impl AppSettings {
    /// Coerce the sessions-pane fields into valid values: an unknown mode falls
    /// back to "expanded" and the width is clamped to the resizable range. Run
    /// on load and on every update so a hand-edited file (or a frontend bug)
    /// can't wedge the pane at 0 px or an unrenderable mode.
    pub fn normalize_sidebar(&mut self) {
        if !SIDEBAR_MODES.contains(&self.sidebar_mode.as_str()) {
            self.sidebar_mode = default_sidebar_mode();
        }
        self.sidebar_width = self
            .sidebar_width
            .clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH);
    }

    /// Drop duplicate recents and truncate to [`MAX_RECENT_CONNECTIONS`].
    ///
    /// The **first** occurrence of an identity wins, because the list is stored
    /// most-recent-first: a frontend that unshifts a new entry without removing
    /// the old one still ends up with the new settings at the front and the
    /// stale row gone. Run on load and on every update, so the invariant holds
    /// for a hand-edited file too.
    pub fn normalize_recents(&mut self) {
        let mut seen = std::collections::HashSet::new();
        self.recent_connections
            .retain(|r| seen.insert(r.identity()));
        self.recent_connections.truncate(MAX_RECENT_CONNECTIONS);
    }

    /// These settings as they are saved and applied.
    pub fn normalized(mut self) -> Self {
        self.normalize_sidebar();
        self.normalize_recents();
        mirror_legacy_theme(&mut self);
        self
    }

    /// Migrate a settings file written before `sidebar_mode` existed: the old
    /// boolean `show_sidebar: false` becomes "hidden", true (or absent) stays
    /// "expanded". Only applies when `sidebar_mode` itself is absent, so a file
    /// carrying both keys keeps the newer one (gh #192).
    fn migrate_legacy_sidebar(&mut self, raw: &serde_json::Value) {
        if raw.get("sidebar_mode").is_some() {
            return;
        }
        if raw.get("show_sidebar").and_then(|v| v.as_bool()) == Some(false) {
            self.sidebar_mode = "hidden".into();
        }
    }
}

/// Manages loading, saving, and updating persistent settings.
///
/// It holds what is in the file, which after a failed save is not what the app
/// runs with.
pub struct SettingsStore {
    settings: AppSettings,
    file: ConfigFile,
}

/// Bring a settings file written before the theme split forward (gh #181).
///
/// Old files carry only `theme` ("system" | "light" | "dark"). That value is a
/// *mode*, so it moves to `mode`; the named-theme fields keep their defaults.
/// Detected by the absence of `mode` in the raw JSON rather than by comparing
/// against a default, since "dark" is both a plausible stored value and the
/// default for the new field.
fn migrate_theme_fields(raw: &serde_json::Value, settings: &mut AppSettings) {
    if raw.get("mode").is_some() {
        return; // already a post-split file
    }
    if let Some(legacy) = raw.get("theme").and_then(|v| v.as_str()) {
        settings.mode = match legacy {
            "system" | "light" | "dark" => legacy.to_string(),
            // An unrecognised legacy value (e.g. a hand-edited "solarized")
            // is not a mode; fall back rather than persist nonsense.
            _ => default_mode(),
        };
    }
}

/// Keep the legacy `theme` field in step with `mode` so an older build reading
/// this file still finds the user's choice where it expects it.
fn mirror_legacy_theme(settings: &mut AppSettings) {
    settings.theme = settings.mode.clone();
}

impl SettingsStore {
    /// Load settings from the given path. A missing file gives the defaults, and
    /// so does a field that can't be read: see [`Self::problem`].
    pub fn load(path: PathBuf) -> Self {
        let (mut settings, file) = ConfigFile::read::<AppSettings>(path);
        // A field that could not be read counts as absent here, so a bad `mode`
        // is still taken from the `theme` that mirrors it.
        migrate_theme_fields(file.contents(), &mut settings);
        settings.migrate_legacy_sidebar(file.contents());
        settings.normalize_sidebar();
        settings.normalize_recents();
        Self { settings, file }
    }

    /// What was wrong with the file when it was loaded.
    pub fn problem(&self) -> Option<&Problem> {
        self.file.problem()
    }

    /// Persist current settings to disk as JSON.
    pub fn save(&self) -> Result<(), String> {
        self.file.write(&self.settings).map_err(write_error)
    }

    /// Return a clone of the current settings.
    pub fn get(&self) -> AppSettings {
        self.settings.clone()
    }

    /// Replace settings and persist to disk. If that fails, the settings stay
    /// what they were, as the file does.
    pub fn update(&mut self, settings: AppSettings) -> Result<(), String> {
        let settings = settings.normalized();
        self.file.write(&settings).map_err(write_error)?;
        self.settings = settings;
        Ok(())
    }

    /// Reset to defaults and persist, or change nothing if that fails.
    pub fn reset(&mut self) -> Result<(), String> {
        let settings = AppSettings::default();
        self.file.write(&settings).map_err(write_error)?;
        self.settings = settings;
        Ok(())
    }
}

fn write_error(e: String) -> String {
    format!("Failed to write settings: {}", e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A unique on-disk path per call.
    ///
    /// The pid + counter suffix keeps concurrent `cargo test` invocations (and
    /// files left behind by a previously killed run) from colliding on a fixed
    /// filename — these tests write real files and then read them back, so a
    /// shared name is a real race, not a theoretical one.
    fn temp_path(name: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        std::env::temp_dir().join(format!(
            "bothwire-settings-test-{}-{}-{}.json",
            name,
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn cleanup(path: &PathBuf) {
        let _ = fs::remove_file(path);
    }

    /// A serial recent for `port`, at `baud`.
    fn serial_recent(port: &str, baud: u32) -> RecentConnection {
        RecentConnection {
            kind: "serial".into(),
            label: port.into(),
            port: Some(port.into()),
            baud_rate: Some(baud),
            data_bits: Some(8),
            stop_bits: Some(1),
            parity: Some("none".into()),
            flow_control: Some("none".into()),
            host: None,
            ssh_port: None,
            username: None,
            identity_file: None,
            port_a: None,
            port_b: None,
            last_used: "2026-01-01T00:00:00Z".into(),
        }
    }

    #[test]
    fn recents_default_to_empty() {
        assert!(AppSettings::default().recent_connections.is_empty());
    }

    #[test]
    fn recent_identity_ignores_speed_and_label() {
        // Reopening the same port faster should update one row, not make two.
        let mut slow = serial_recent("/dev/ttyUSB0", 9600);
        slow.label = "The GPS".into();
        assert_eq!(
            slow.identity(),
            serial_recent("/dev/ttyUSB0", 115200).identity()
        );
        assert_ne!(
            serial_recent("/dev/ttyUSB0", 9600).identity(),
            serial_recent("/dev/ttyUSB1", 9600).identity()
        );
    }

    #[test]
    fn recent_identity_separates_the_kinds() {
        let ssh = RecentConnection {
            kind: "ssh".into(),
            label: "pi@rpi".into(),
            host: Some("rpi".into()),
            ssh_port: Some(22),
            username: Some("pi".into()),
            ..serial_recent("", 0)
        };
        let mut other_user = ssh.clone();
        other_user.username = Some("root".into());
        assert_ne!(ssh.identity(), other_user.identity());

        // A local shell has no target, so all of them are one entry — ten
        // identical "Local Shell" rows would be noise, not history.
        let shell_a = RecentConnection {
            kind: "shell".into(),
            ..serial_recent("", 0)
        };
        let shell_b = RecentConnection {
            kind: "shell".into(),
            label: "x".into(),
            ..serial_recent("", 0)
        };
        assert_eq!(shell_a.identity(), shell_b.identity());
    }

    #[test]
    fn normalize_recents_keeps_the_first_of_each_identity() {
        // Stored most-recent-first, so the first occurrence is the newest: a
        // frontend that unshifts without removing the old row still ends up
        // with the *new* settings and no stale duplicate.
        let mut s = AppSettings {
            recent_connections: vec![
                serial_recent("/dev/ttyUSB0", 115200),
                serial_recent("/dev/ttyUSB1", 9600),
                serial_recent("/dev/ttyUSB0", 9600),
            ],
            ..Default::default()
        };
        s.normalize_recents();
        assert_eq!(s.recent_connections.len(), 2);
        assert_eq!(s.recent_connections[0].baud_rate, Some(115200));
        assert_eq!(
            s.recent_connections[1].port.as_deref(),
            Some("/dev/ttyUSB1")
        );
    }

    #[test]
    fn normalize_recents_bounds_the_list() {
        let mut s = AppSettings {
            recent_connections: (0..40)
                .map(|i| serial_recent(&format!("/dev/ttyUSB{i}"), 115200))
                .collect(),
            ..Default::default()
        };
        s.normalize_recents();
        assert_eq!(s.recent_connections.len(), MAX_RECENT_CONNECTIONS);
        // Truncation keeps the front, which is the most recent end.
        assert_eq!(
            s.recent_connections[0].port.as_deref(),
            Some("/dev/ttyUSB0")
        );
    }

    #[test]
    fn update_enforces_the_recents_invariants() {
        // The bound has to hold against whatever the frontend sends, not only
        // against what it is supposed to send.
        let path = temp_path("recents-update");
        let mut store = SettingsStore::load(path.clone());
        let mut s = store.get();
        s.recent_connections = (0..25)
            .map(|i| serial_recent(&format!("/dev/ttyUSB{}", i % 3), 115200))
            .collect();
        store.update(s).unwrap();
        assert_eq!(store.get().recent_connections.len(), 3);

        // ...and again on load, so a hand-edited file is normalized too.
        let reloaded = SettingsStore::load(path.clone());
        assert_eq!(reloaded.get().recent_connections.len(), 3);
        cleanup(&path);
    }

    #[test]
    fn recents_survive_a_save_load_round_trip() {
        let path = temp_path("recents-roundtrip");
        let mut store = SettingsStore::load(path.clone());
        let mut s = store.get();
        s.recent_connections = vec![serial_recent("/dev/ttyUSB0", 57600)];
        store.update(s).unwrap();

        let reloaded = SettingsStore::load(path.clone());
        let r = &reloaded.get().recent_connections[0];
        assert_eq!(r.port.as_deref(), Some("/dev/ttyUSB0"));
        assert_eq!(r.baud_rate, Some(57600));
        assert_eq!(r.last_used, "2026-01-01T00:00:00Z");
        cleanup(&path);
    }

    #[test]
    fn a_settings_file_without_recents_still_loads() {
        // Every older settings.json on disk lacks the key.
        let path = temp_path("recents-absent");
        fs::write(&path, r#"{"font_size": 16}"#).unwrap();
        let store = SettingsStore::load(path.clone());
        assert_eq!(store.get().font_size, 16);
        assert!(store.get().recent_connections.is_empty());
        cleanup(&path);
    }

    #[test]
    fn test_default_settings() {
        let s = AppSettings::default();
        assert_eq!(s.font_size, 14);
        assert_eq!(s.font_family, "JetBrains Mono");
        assert_eq!(s.line_ending, "cr_to_crlf");
        assert!(!s.local_echo);
        assert!(!s.echo_tx_gray);
        assert_eq!(s.scrollback, 10000);
        assert_eq!(s.theme, "dark");
        assert_eq!(s.language, "en");
        assert_eq!(s.sidebar_mode, "expanded");
        assert_eq!(s.sidebar_width, 220);
        assert_eq!(s.layout, "sidebar");
        assert!(!s.show_hex_view);
        assert!(!s.show_decoder);
        assert!(!s.show_script);
        assert_eq!(s.default_baud, 115200);
        assert_eq!(s.default_data_bits, 8);
        assert_eq!(s.default_stop_bits, 1);
        assert_eq!(s.default_parity, "none");
        assert_eq!(s.default_flow_control, "none");
        assert_eq!(s.batch_folder_path, None);
        assert!(s.batch_stop_on_failure);
        assert_eq!(s.batch_delay_sec, 0);
        assert!(s.hex_color_rules.is_empty());
        // Keybindings populate from the default table.
        assert_eq!(
            s.keybindings.get("toggle_hex").map(String::as_str),
            Some("Cmd+Shift+H")
        );
        assert_eq!(
            s.keybindings.get("send_break").map(String::as_str),
            Some("Cmd+B")
        );
        assert_eq!(
            s.keybindings.get("run_macro_1").map(String::as_str),
            Some("Ctrl+1")
        );
        // Unbound-by-default actions are present with an empty value.
        assert_eq!(s.keybindings.get("send_file").map(String::as_str), Some(""));
    }

    fn rule(start: u8, end: u8, color: &str) -> HexColorRule {
        HexColorRule {
            start,
            end,
            color: color.into(),
            label: String::new(),
        }
    }

    #[test]
    fn test_default_keybindings_has_no_duplicate_bindings() {
        // No two distinct actions should share the same (non-empty) shortcut.
        let mut seen: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
        for (id, sc) in DEFAULT_KEYBINDINGS {
            if sc.is_empty() {
                continue;
            }
            if let Some(prev) = seen.insert(sc, id) {
                panic!("Default shortcut {sc} bound to both {prev} and {id}");
            }
        }
    }

    #[test]
    fn test_keybindings_roundtrip() {
        let path = temp_path("keybindings-roundtrip");
        cleanup(&path);

        let mut store = SettingsStore::load(path.clone());
        store
            .settings
            .keybindings
            .insert("toggle_hex".into(), "Cmd+Option+H".into());
        store
            .settings
            .keybindings
            .insert("custom_action".into(), "Cmd+Shift+Z".into());
        store.save().unwrap();

        let store2 = SettingsStore::load(path.clone());
        let kb = store2.get().keybindings;
        assert_eq!(
            kb.get("toggle_hex").map(String::as_str),
            Some("Cmd+Option+H")
        );
        assert_eq!(
            kb.get("custom_action").map(String::as_str),
            Some("Cmd+Shift+Z")
        );
        // Untouched defaults survive the round-trip.
        assert_eq!(kb.get("send_break").map(String::as_str), Some("Cmd+B"));

        cleanup(&path);
    }

    #[test]
    fn test_keybindings_default_when_missing_from_json() {
        let path = temp_path("keybindings-partial");
        cleanup(&path);
        // Legacy settings file written before keybindings existed.
        std::fs::write(&path, r#"{"font_size": 14}"#).unwrap();

        let store = SettingsStore::load(path.clone());
        let s = store.get();
        assert_eq!(
            s.keybindings.get("toggle_hex").map(String::as_str),
            Some("Cmd+Shift+H")
        );
        assert_eq!(s.keybindings, default_keybindings());

        cleanup(&path);
    }

    #[test]
    fn test_resolve_no_rules_returns_none() {
        assert_eq!(resolve_hex_color(&[], 0x02), None);
    }

    #[test]
    fn test_resolve_single_value_match() {
        let rules = vec![rule(0x02, 0x02, "#FF0000")];
        assert_eq!(resolve_hex_color(&rules, 0x02), Some("#FF0000"));
        assert_eq!(resolve_hex_color(&rules, 0x03), None);
    }

    #[test]
    fn test_resolve_range_match_inclusive() {
        let rules = vec![rule(0x10, 0x1F, "#00FF00")];
        assert_eq!(resolve_hex_color(&rules, 0x10), Some("#00FF00")); // lower bound
        assert_eq!(resolve_hex_color(&rules, 0x1F), Some("#00FF00")); // upper bound
        assert_eq!(resolve_hex_color(&rules, 0x18), Some("#00FF00")); // inside
        assert_eq!(resolve_hex_color(&rules, 0x20), None); // just outside
    }

    #[test]
    fn test_resolve_value_takes_precedence_over_range() {
        // A broad range plus an exact single-value rule overlapping it.
        // Order intentionally puts the range first to prove width (not order) wins.
        let rules = vec![rule(0x00, 0xFF, "#RANGE0"), rule(0x06, 0x06, "#ACK000")];
        assert_eq!(resolve_hex_color(&rules, 0x06), Some("#ACK000")); // narrower wins
        assert_eq!(resolve_hex_color(&rules, 0x07), Some("#RANGE0")); // falls to range
    }

    #[test]
    fn test_resolve_narrower_range_wins() {
        let rules = vec![rule(0x00, 0x7F, "#WIDE00"), rule(0x20, 0x2F, "#NARROW")];
        assert_eq!(resolve_hex_color(&rules, 0x25), Some("#NARROW"));
        assert_eq!(resolve_hex_color(&rules, 0x10), Some("#WIDE00"));
    }

    #[test]
    fn test_resolve_equal_width_tie_breaks_to_first() {
        let rules = vec![rule(0x02, 0x02, "#FIRST0"), rule(0x02, 0x02, "#SECOND")];
        assert_eq!(resolve_hex_color(&rules, 0x02), Some("#FIRST0"));
    }

    #[test]
    fn test_resolve_reversed_bounds_normalized() {
        // start > end should still match the inclusive range.
        let rules = vec![rule(0x1F, 0x10, "#REV000")];
        assert_eq!(resolve_hex_color(&rules, 0x18), Some("#REV000"));
        assert_eq!(resolve_hex_color(&rules, 0x10), Some("#REV000"));
        assert_eq!(resolve_hex_color(&rules, 0x1F), Some("#REV000"));
    }

    #[test]
    fn test_hex_color_rules_roundtrip() {
        let path = temp_path("hex-color-roundtrip");
        cleanup(&path);

        let mut store = SettingsStore::load(path.clone());
        store.settings.hex_color_rules = vec![
            HexColorRule {
                start: 0x02,
                end: 0x02,
                color: "#FF8800".into(),
                label: "STX".into(),
            },
            rule(0x80, 0xFF, "#8888FF"),
        ];
        store.save().unwrap();

        let store2 = SettingsStore::load(path.clone());
        let rules = store2.get().hex_color_rules;
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].start, 0x02);
        assert_eq!(rules[0].label, "STX");
        assert_eq!(rules[0].color, "#FF8800");
        assert_eq!(rules[1].start, 0x80);
        assert_eq!(rules[1].end, 0xFF);

        cleanup(&path);
    }

    #[test]
    fn test_hex_color_rules_default_when_missing_from_json() {
        let path = temp_path("hex-color-partial");
        cleanup(&path);
        std::fs::write(&path, r#"{"font_size": 14}"#).unwrap();

        let store = SettingsStore::load(path.clone());
        assert!(store.get().hex_color_rules.is_empty());

        cleanup(&path);
    }

    #[test]
    fn test_batch_config_roundtrip() {
        let path = temp_path("batch-roundtrip");
        cleanup(&path);

        let mut store = SettingsStore::load(path.clone());
        store.settings.batch_folder_path = Some("/home/dev/scripts".into());
        store.settings.batch_stop_on_failure = false;
        store.settings.batch_delay_sec = 5;
        store.save().unwrap();

        let store2 = SettingsStore::load(path.clone());
        assert_eq!(
            store2.get().batch_folder_path.as_deref(),
            Some("/home/dev/scripts")
        );
        assert!(!store2.get().batch_stop_on_failure);
        assert_eq!(store2.get().batch_delay_sec, 5);

        cleanup(&path);
    }

    #[test]
    fn test_batch_config_defaults_when_missing_from_json() {
        let path = temp_path("batch-partial");
        cleanup(&path);
        // Legacy settings file written before batch fields existed.
        std::fs::write(&path, r#"{"font_size": 14}"#).unwrap();

        let store = SettingsStore::load(path.clone());
        let s = store.get();
        assert_eq!(s.batch_folder_path, None);
        assert!(s.batch_stop_on_failure);
        assert_eq!(s.batch_delay_sec, 0);

        cleanup(&path);
    }

    // ── Sessions pane: mode + width (gh #192) ──────────────────────────────

    #[test]
    fn test_sidebar_mode_and_width_roundtrip() {
        let path = temp_path("sidebar-roundtrip");
        cleanup(&path);

        let mut store = SettingsStore::load(path.clone());
        let mut s = store.get();
        s.sidebar_mode = "rail".into();
        s.sidebar_width = 300;
        store.update(s).unwrap();

        let store2 = SettingsStore::load(path.clone());
        assert_eq!(store2.get().sidebar_mode, "rail");
        assert_eq!(store2.get().sidebar_width, 300);

        cleanup(&path);
    }

    #[test]
    fn test_sidebar_width_is_clamped_on_update_and_load() {
        let path = temp_path("sidebar-clamp");
        cleanup(&path);

        let mut store = SettingsStore::load(path.clone());
        let mut s = store.get();
        s.sidebar_width = 5; // below the minimum
        store.update(s).unwrap();
        assert_eq!(store.get().sidebar_width, SIDEBAR_MIN_WIDTH);

        // A hand-edited file above the maximum is clamped when read back.
        fs::write(&path, r#"{"sidebar_width": 9000}"#).unwrap();
        let store2 = SettingsStore::load(path.clone());
        assert_eq!(store2.get().sidebar_width, SIDEBAR_MAX_WIDTH);

        cleanup(&path);
    }

    #[test]
    fn test_unknown_sidebar_mode_falls_back_to_expanded() {
        let path = temp_path("sidebar-unknown-mode");
        cleanup(&path);

        fs::write(&path, r#"{"sidebar_mode": "collapsed"}"#).unwrap();
        let store = SettingsStore::load(path.clone());
        assert_eq!(store.get().sidebar_mode, "expanded");

        cleanup(&path);
    }

    #[test]
    fn test_legacy_show_sidebar_false_migrates_to_hidden() {
        let path = temp_path("sidebar-legacy-hidden");
        cleanup(&path);

        // Settings file written before `sidebar_mode` existed.
        fs::write(&path, r#"{"show_sidebar": false, "layout": "sidebar"}"#).unwrap();
        let store = SettingsStore::load(path.clone());
        assert_eq!(store.get().sidebar_mode, "hidden");

        // The legacy `true` (and the missing case) stay expanded.
        fs::write(&path, r#"{"show_sidebar": true}"#).unwrap();
        assert_eq!(
            SettingsStore::load(path.clone()).get().sidebar_mode,
            "expanded"
        );

        // A file carrying both keys keeps the newer `sidebar_mode`.
        fs::write(&path, r#"{"show_sidebar": false, "sidebar_mode": "rail"}"#).unwrap();
        assert_eq!(SettingsStore::load(path.clone()).get().sidebar_mode, "rail");

        cleanup(&path);
    }

    #[test]
    fn test_layout_roundtrip() {
        let path = temp_path("layout-roundtrip");
        cleanup(&path);

        let mut store = SettingsStore::load(path.clone());
        store.settings.layout = "tabs".into();
        store.save().unwrap();

        let store2 = SettingsStore::load(path.clone());
        assert_eq!(store2.get().layout, "tabs");

        cleanup(&path);
    }

    #[test]
    fn test_layout_defaults_when_missing_from_json() {
        let path = temp_path("layout-partial");
        cleanup(&path);
        // Legacy settings file written before the layout field existed.
        std::fs::write(&path, r#"{"font_size": 14}"#).unwrap();

        let store = SettingsStore::load(path.clone());
        assert_eq!(store.get().layout, "sidebar");

        cleanup(&path);
    }

    #[test]
    fn test_save_load_roundtrip() {
        let path = temp_path("roundtrip");
        cleanup(&path);

        let mut store = SettingsStore::load(path.clone());
        store.settings.font_size = 20;
        store.settings.font_family = "Fira Code".into();
        store.settings.local_echo = true;
        store.settings.echo_tx_gray = true;
        store.settings.default_baud = 9600;
        store.settings.language = "es".into();
        store.save().unwrap();

        let store2 = SettingsStore::load(path.clone());
        assert_eq!(store2.get().font_size, 20);
        assert_eq!(store2.get().font_family, "Fira Code");
        assert!(store2.get().local_echo);
        assert!(store2.get().echo_tx_gray);
        assert_eq!(store2.get().default_baud, 9600);
        assert_eq!(store2.get().language, "es");

        cleanup(&path);
    }

    // ── Theme mode/named-theme split (gh #181) ───────────────────────────

    /// A settings file written before the split carries only `theme`, which is
    /// really a *mode*. It must land in `mode`, not be mistaken for a theme
    /// name, and the named-theme fields take their defaults.
    #[test]
    fn test_migrates_legacy_theme_to_mode() {
        for legacy in ["system", "light", "dark"] {
            let path = temp_path(&format!("migrate-{}", legacy));
            cleanup(&path);
            fs::write(&path, format!(r#"{{"theme": "{}"}}"#, legacy)).unwrap();

            let store = SettingsStore::load(path.clone());
            let s = store.get();
            assert_eq!(s.mode, legacy, "legacy theme {} should become mode", legacy);
            assert_eq!(s.theme_light, "light");
            assert_eq!(s.theme_dark, "dark");
            cleanup(&path);
        }
    }

    /// An unrecognised legacy value is not a mode; don't persist nonsense.
    #[test]
    fn test_migrates_unknown_legacy_theme_to_default_mode() {
        let path = temp_path("migrate-unknown");
        cleanup(&path);
        fs::write(&path, r#"{"theme": "solarized"}"#).unwrap();

        let store = SettingsStore::load(path.clone());
        assert_eq!(store.get().mode, "dark");
        cleanup(&path);
    }

    /// A post-split file is left alone — `mode` present means no migration,
    /// even when `theme` disagrees.
    #[test]
    fn test_does_not_remigrate_post_split_file() {
        let path = temp_path("no-remigrate");
        cleanup(&path);
        fs::write(
            &path,
            r#"{"mode": "system", "theme": "dark", "theme_dark": "midnight"}"#,
        )
        .unwrap();

        let store = SettingsStore::load(path.clone());
        let s = store.get();
        assert_eq!(s.mode, "system");
        assert_eq!(s.theme_dark, "midnight");
        cleanup(&path);
    }

    /// Saving mirrors `mode` back into the legacy field so an older build
    /// reading this file still finds the user's choice.
    #[test]
    fn test_update_mirrors_mode_into_legacy_theme() {
        let path = temp_path("mirror-legacy");
        cleanup(&path);

        let mut store = SettingsStore::load(path.clone());
        let mut settings = store.get().clone();
        settings.mode = "system".into();
        settings.theme = "dark".into(); // stale
        store.update(settings).unwrap();

        assert_eq!(store.get().theme, "system");
        // ...and it survives a round-trip through disk.
        let reloaded = SettingsStore::load(path.clone());
        assert_eq!(reloaded.get().theme, "system");
        assert_eq!(reloaded.get().mode, "system");
        cleanup(&path);
    }

    #[test]
    fn test_theme_defaults() {
        let s = AppSettings::default();
        assert_eq!(s.mode, "dark");
        assert_eq!(s.theme_light, "light");
        assert_eq!(s.theme_dark, "dark");
    }

    #[test]
    fn test_partial_json() {
        let path = temp_path("partial");
        cleanup(&path);

        // Write JSON with only some fields
        fs::write(&path, r#"{"font_size": 24, "theme": "light"}"#).unwrap();

        let store = SettingsStore::load(path.clone());
        let s = store.get();
        assert_eq!(s.font_size, 24);
        assert_eq!(s.theme, "light");
        // Missing fields should use defaults
        assert_eq!(s.font_family, "JetBrains Mono");
        assert_eq!(s.scrollback, 10000);
        assert_eq!(s.default_baud, 115200);
        assert!(!s.local_echo);
        assert!(!s.echo_tx_gray);
        assert_eq!(s.sidebar_mode, "expanded");
        assert_eq!(s.sidebar_width, 220);
        // `language` was absent from this legacy JSON → falls back to default.
        assert_eq!(s.language, "en");

        cleanup(&path);
    }

    // ── Damaged files and failed writes (gh #384) ────────────────────────

    /// `settings.json` with `json` in it, in a directory of its own.
    fn file_with(json: &str) -> (PathBuf, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, json).unwrap();
        (path, dir)
    }

    /// The contents of everything beside `path`.
    fn copies(path: &std::path::Path) -> Vec<String> {
        fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p != path)
            .map(|p| fs::read_to_string(p).unwrap())
            .collect()
    }

    #[test]
    fn a_damaged_file_gives_the_defaults_and_is_kept() {
        for damaged in [
            "this is not json!!!{{{",
            // What a crash in the middle of an in-place write leaves.
            r#"{"font_size": 20, "mode": "li"#,
            "",
            // JSON, but not settings.
            "[]",
            "null",
        ] {
            let (path, _dir) = file_with(damaged);
            for _ in 0..3 {
                let store = SettingsStore::load(path.clone());
                assert_eq!(store.get(), AppSettings::default(), "{damaged}");
            }
            let mut store = SettingsStore::load(path.clone());
            store.update(AppSettings::default()).unwrap();
            assert_eq!(copies(&path), [damaged]);
        }
    }

    #[test]
    fn a_bad_field_does_not_reset_the_others() {
        let json = r##"{
            "font_size": -3,
            "font_family": "Fira Code",
            "local_echo": "yes",
            "scrollback": 500,
            "default_data_bits": 300,
            "layout": "tabs",
            "sidebar_mode": "rail",
            "hex_color_rules": [
                {"start": 2, "end": 2, "color": "#FF8800"},
                {"start": 999, "end": 2, "color": "#FF8800", "label": "STX"}
            ],
            "recent_connections": [
                {"kind": "serial", "label": "GPS", "port": "/dev/ttyUSB0", "baud_rate": "fast"},
                {"kind": "shell", "label": "Local Shell"}
            ],
            "keybindings": {"toggle_hex": "Cmd+J", "send_break": 5}
        }"##;
        let (path, _dir) = file_with(json);
        let s = SettingsStore::load(path.clone()).get();
        assert_eq!(s.font_size, default_font_size());
        assert_eq!(s.font_family, "Fira Code");
        assert!(!s.local_echo);
        assert_eq!(s.scrollback, 500);
        assert_eq!(s.default_data_bits, default_data_bits());
        assert_eq!(s.layout, "tabs");
        assert_eq!(s.sidebar_mode, "rail");
        // A list or a table loses the bad entries, not the good ones.
        assert_eq!(s.hex_color_rules, [rule(2, 2, "#FF8800")]);
        assert_eq!(s.recent_connections.len(), 1);
        assert_eq!(s.recent_connections[0].kind, "shell");
        assert_eq!(s.keybindings["toggle_hex"], "Cmd+J");
        assert!(!s.keybindings.contains_key("send_break"));
        assert_eq!(copies(&path), [json]);
    }

    #[test]
    fn the_bad_fields_are_named() {
        let (path, _dir) =
            file_with(r#"{"font_size": -3, "layout": "tabs", "keybindings": {"send_break": 5}}"#);
        let store = SettingsStore::load(path.clone());
        let problem = store.problem().unwrap();
        assert_eq!(problem.file, path.display().to_string());
        assert_eq!(problem.unreadable, None);
        assert_eq!(problem.lost, ["font_size", "keybindings.send_break"]);

        let (path, _dir) = file_with(r#"{"layout": "tabs"}"#);
        assert_eq!(SettingsStore::load(path).problem(), None);
    }

    #[test]
    fn a_bad_mode_is_taken_from_the_theme_that_mirrors_it() {
        let (path, _dir) = file_with(r#"{"mode": 1, "theme": "light"}"#);
        assert_eq!(SettingsStore::load(path).get().mode, "light");
    }

    #[test]
    fn a_failed_write_leaves_memory_and_file_as_they_were() {
        let (path, _dir) = file_with(r#"{"font_size": 20}"#);
        let mut store = SettingsStore::load(path.clone());
        let before = store.get();
        // A directory where the file goes: no write can succeed.
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();

        let mut changed = before.clone();
        changed.font_size = 30;
        assert!(store.update(changed).is_err());
        assert_eq!(store.get(), before);
        assert!(store.reset().is_err());
        assert_eq!(store.get(), before);
    }

    #[test]
    fn a_save_never_changes_the_old_file() {
        // A second name for the old file shows what happens to it: written in
        // place, it would have been empty for a moment.
        let old = r#"{"font_size": 20}"#;
        let (path, dir) = file_with(old);
        let other_name = dir.path().join("old");
        fs::hard_link(&path, &other_name).unwrap();

        let mut store = SettingsStore::load(path.clone());
        store.update(AppSettings::default()).unwrap();
        assert_eq!(fs::read_to_string(&other_name).unwrap(), old);
        assert_eq!(SettingsStore::load(path).get(), AppSettings::default());
    }

    #[test]
    fn test_update_persists() {
        let path = temp_path("update");
        cleanup(&path);

        let mut store = SettingsStore::load(path.clone());
        let mut settings = store.get();
        settings.font_size = 36;
        settings.scrollback = 50000;
        settings.show_hex_view = true;
        store.update(settings).unwrap();

        let store2 = SettingsStore::load(path.clone());
        assert_eq!(store2.get().font_size, 36);
        assert_eq!(store2.get().scrollback, 50000);
        assert!(store2.get().show_hex_view);

        cleanup(&path);
    }

    #[test]
    fn test_reset() {
        let path = temp_path("reset");
        cleanup(&path);

        let mut store = SettingsStore::load(path.clone());
        store.settings.font_size = 48;
        store.settings.theme = "solarized".into();
        store.save().unwrap();

        store.reset().unwrap();
        assert_eq!(store.get(), AppSettings::default());

        // Verify persistence
        let store2 = SettingsStore::load(path.clone());
        assert_eq!(store2.get(), AppSettings::default());

        cleanup(&path);
    }

    /// The frontend seeds its panel layout from these fields on startup and
    /// writes them back on every toggle (gh #193), so a save/load round trip
    /// has to preserve all of them — including the non-default `sidebar_mode`
    /// (gh #192 replaced the old `show_sidebar` boolean), which a missing-field
    /// `serde(default)` would flip back to "expanded".
    #[test]
    fn test_panel_visibility_round_trip() {
        let path = temp_path("panels");
        cleanup(&path);

        let mut store = SettingsStore::load(path.clone());
        let mut settings = store.get();
        settings.sidebar_mode = "hidden".to_string();
        settings.show_hex_view = true;
        settings.show_decoder = true;
        settings.show_script = true;
        store.update(settings).unwrap();

        let store2 = SettingsStore::load(path.clone());
        let loaded = store2.get();
        assert_eq!(loaded.sidebar_mode, "hidden");
        assert!(loaded.show_hex_view);
        assert!(loaded.show_decoder);
        assert!(loaded.show_script);

        // Reset restores the default layout the frontend then re-applies.
        let mut store3 = SettingsStore::load(path.clone());
        store3.reset().unwrap();
        let defaults = SettingsStore::load(path.clone()).get();
        assert_eq!(defaults.sidebar_mode, "expanded");
        assert!(!defaults.show_hex_view);
        assert!(!defaults.show_decoder);
        assert!(!defaults.show_script);

        cleanup(&path);
    }
}

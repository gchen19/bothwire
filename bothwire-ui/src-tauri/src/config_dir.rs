//! Where the app, the CLI and the MCP server keep their files.
//!
//! Every config path goes through here, so the directory's name and any move of
//! its contents (gh #368) are decided in one place.

use std::path::PathBuf;

/// The config directory's name inside the platform's own.
const DIR_NAME: &str = "bothwire";

/// `~/.config/bothwire` on Linux, `~/Library/Application Support/bothwire` on
/// macOS, `%APPDATA%\bothwire` on Windows. `None` when the platform has no
/// config directory, e.g. a service account without a home.
pub fn config_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join(DIR_NAME))
}

/// `name` inside [`config_dir`], or under the working directory without one.
pub fn config_path(name: &str) -> PathBuf {
    config_dir()
        .unwrap_or_else(|| PathBuf::from(DIR_NAME))
        .join(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_files_live_in_the_bothwire_directory() {
        let path = config_path("settings.json");
        assert!(path.ends_with("bothwire/settings.json"), "got: {path:?}");
    }
}

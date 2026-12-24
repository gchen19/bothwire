//! Where the app, the CLI and the MCP server keep their files.
//!
//! Every config path goes through here, so the directory's name and any move of
//! its contents (gh #368) are decided in one place.

use std::path::PathBuf;

/// The config directory's name inside the platform's own.
const DIR_NAME: &str = "bothwire";

/// Moves the whole directory, e.g. to keep a development build away from the
/// files of an installed one (gh #422). Its value is the directory itself:
/// nothing is added to it. A variable for a single file still wins for that file.
const DIR_VAR: &str = "BOTHWIRE_CONFIG_DIR";

/// `BOTHWIRE_CONFIG_DIR` if it is set. Otherwise `~/.config/bothwire` on Linux,
/// `~/Library/Application Support/bothwire` on macOS, `%APPDATA%\bothwire` on
/// Windows. `None` when the platform has no config directory, e.g. a service
/// account without a home.
pub fn config_dir() -> Option<PathBuf> {
    env_path(DIR_VAR).or_else(|| dirs::config_dir().map(|d| d.join(DIR_NAME)))
}

/// The path in an environment variable. An empty value counts as unset. A
/// relative path starts at the working directory: ignoring it would quietly use
/// the very files it was meant to keep out of reach.
pub fn env_path(name: &str) -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os(name).filter(|v| !v.is_empty())?);
    Some(match std::env::current_dir() {
        Ok(dir) => dir.join(path), // `path` itself if that is absolute
        Err(_) => path,
    })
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
        if std::env::var_os(DIR_VAR).is_some() {
            return; // a developer's own choice; `tests/config_dir.rs` covers it
        }
        let path = config_path("settings.json");
        assert!(path.ends_with("bothwire/settings.json"), "got: {path:?}");
    }
}

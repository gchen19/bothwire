use crate::config_file::{ConfigFile, Problem};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// A saved connection profile — named serial port configuration.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ConnectionProfile {
    pub id: String,
    pub name: String,
    pub port: String,
    pub baud_rate: u32,
    pub data_bits: u8,
    pub stop_bits: u8,
    pub parity: String,
    #[serde(deserialize_with = "flow_control_name")]
    pub flow_control: String,
    pub last_used: Option<String>,
}

/// Before v0.1.0 the profile editor saved two names that opening a port refuses.
fn flow_control_name<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let name = String::deserialize(d)?;
    Ok(match name.as_str() {
        "rts_cts" => "hardware".into(),
        "xon_xoff" => "software".into(),
        _ => name,
    })
}

/// Persists connection profiles to a JSON file on disk.
pub struct ProfileStore {
    profiles: Vec<ConnectionProfile>,
    file: ConfigFile,
}

impl Default for ProfileStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ProfileStore {
    /// Create an empty store (for testing).
    pub fn new() -> Self {
        ProfileStore {
            profiles: Vec::new(),
            file: ConfigFile::new(PathBuf::from("/tmp/bothwire-profiles-test.json")),
        }
    }

    /// Load profiles from a JSON file. Creates an empty store if the file doesn't exist.
    /// Profiles that can't be read are left out: see [`Self::problem`].
    pub fn load(path: PathBuf) -> Self {
        let (profiles, file) = ConfigFile::read::<Vec<ConnectionProfile>>(path);
        Self { profiles, file }
    }

    /// What was wrong with the file when it was loaded.
    pub fn problem(&self) -> Option<&Problem> {
        self.file.problem()
    }

    /// Persist current profiles to disk.
    pub fn save(&self) -> Result<(), String> {
        self.file
            .write(&self.profiles)
            .map_err(|e| format!("Failed to write profiles file: {}", e))
    }

    /// Return all profiles sorted by last_used (most recent first).
    /// Profiles without a last_used timestamp are sorted to the end.
    pub fn list(&self) -> Vec<ConnectionProfile> {
        let mut sorted = self.profiles.clone();
        sorted.sort_by(|a, b| {
            match (&a.last_used, &b.last_used) {
                (Some(a_ts), Some(b_ts)) => b_ts.cmp(a_ts), // Most recent first
                (Some(_), None) => std::cmp::Ordering::Less, // a has timestamp, sorts before b
                (None, Some(_)) => std::cmp::Ordering::Greater, // b has timestamp, sorts before a
                (None, None) => a.name.cmp(&b.name),        // Both unused, alphabetical
            }
        });
        sorted
    }

    /// Add a new profile or update an existing one (matched by id).
    pub fn add(&mut self, profile: ConnectionProfile) {
        if let Some(idx) = self.profiles.iter().position(|p| p.id == profile.id) {
            self.profiles[idx] = profile;
        } else {
            self.profiles.push(profile);
        }
    }

    /// Remove a profile by id. Returns true if found.
    pub fn remove(&mut self, id: &str) -> bool {
        let len_before = self.profiles.len();
        self.profiles.retain(|p| p.id != id);
        self.profiles.len() < len_before
    }

    /// Get a profile by id.
    pub fn get(&self, id: &str) -> Option<&ConnectionProfile> {
        self.profiles.iter().find(|p| p.id == id)
    }

    /// Find a profile by name (case-insensitive).
    pub fn get_by_name(&self, name: &str) -> Option<&ConnectionProfile> {
        self.profiles
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(name))
    }

    /// Update the last_used timestamp for a profile.
    pub fn mark_used(&mut self, id: &str) -> bool {
        if let Some(profile) = self.profiles.iter_mut().find(|p| p.id == id) {
            profile.last_used = Some(chrono::Utc::now().to_rfc3339());
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path() -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("bothwire-profile-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("profiles.json")
    }

    fn make_profile(id: &str, name: &str, baud: u32) -> ConnectionProfile {
        ConnectionProfile {
            id: id.into(),
            name: name.into(),
            port: "/dev/ttyUSB0".into(),
            baud_rate: baud,
            data_bits: 8,
            stop_bits: 1,
            parity: "none".into(),
            flow_control: "none".into(),
            last_used: None,
        }
    }

    #[test]
    fn test_add_and_list() {
        let path = temp_path();
        let mut store = ProfileStore::load(path.clone());

        store.add(make_profile("id1", "Arduino Uno", 9600));
        store.add(make_profile("id2", "ESP32", 115200));

        let list = store.list();
        assert_eq!(list.len(), 2);
        // Both have no last_used, so sorted by name
        assert_eq!(list[0].name, "Arduino Uno");
        assert_eq!(list[1].name, "ESP32");

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_remove() {
        let path = temp_path();
        let mut store = ProfileStore::load(path.clone());

        store.add(make_profile("id1", "ToDelete", 9600));
        assert_eq!(store.list().len(), 1);

        let removed = store.remove("id1");
        assert!(removed);
        assert!(store.list().is_empty());

        // Remove non-existent
        let removed = store.remove("nope");
        assert!(!removed);

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_save_load_persistence() {
        let path = temp_path();

        {
            let mut store = ProfileStore::load(path.clone());
            let mut p = make_profile("id1", "Persisted Device", 115200);
            p.parity = "even".into();
            p.flow_control = "hardware".into();
            store.add(p);
            store.save().unwrap();
        }

        // Reload from file
        let store2 = ProfileStore::load(path.clone());
        assert_eq!(store2.list().len(), 1);
        let p = store2.get("id1").unwrap();
        assert_eq!(p.name, "Persisted Device");
        assert_eq!(p.baud_rate, 115200);
        assert_eq!(p.parity, "even");
        assert_eq!(p.flow_control, "hardware");

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// The profile editor used to save names that opening a port refuses (gh #424).
    #[test]
    fn flow_control_names_of_older_profiles_are_understood() {
        for (saved, name) in [
            ("rts_cts", "hardware"),
            ("xon_xoff", "software"),
            ("hardware", "hardware"),
            ("none", "none"),
        ] {
            let mut json = serde_json::to_value(make_profile("id1", "Board", 9600)).unwrap();
            json["flow_control"] = saved.into();
            let profile: ConnectionProfile = serde_json::from_value(json).unwrap();
            assert_eq!(profile.flow_control, name, "saved as {saved}");
        }
    }

    #[test]
    fn test_get_by_name() {
        let path = temp_path();
        let mut store = ProfileStore::load(path.clone());

        store.add(make_profile("id1", "Arduino Uno", 9600));
        store.add(make_profile("id2", "ESP32", 115200));

        let found = store.get_by_name("esp32").unwrap();
        assert_eq!(found.id, "id2");

        let found = store.get_by_name("ARDUINO UNO").unwrap();
        assert_eq!(found.id, "id1");

        assert!(store.get_by_name("nonexistent").is_none());

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_mark_used_updates_timestamp() {
        let path = temp_path();
        let mut store = ProfileStore::load(path.clone());

        store.add(make_profile("id1", "Device", 9600));
        assert!(store.get("id1").unwrap().last_used.is_none());

        let result = store.mark_used("id1");
        assert!(result);
        assert!(store.get("id1").unwrap().last_used.is_some());

        // Non-existent id returns false
        assert!(!store.mark_used("nonexistent"));

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_list_sorted_by_last_used() {
        let path = temp_path();
        let mut store = ProfileStore::load(path.clone());

        let mut p1 = make_profile("id1", "Old Device", 9600);
        p1.last_used = Some("2024-01-01T00:00:00Z".into());

        let mut p2 = make_profile("id2", "New Device", 115200);
        p2.last_used = Some("2024-06-15T12:00:00Z".into());

        let p3 = make_profile("id3", "Never Used", 57600);
        // no last_used

        store.add(p1);
        store.add(p2);
        store.add(p3);

        let list = store.list();
        assert_eq!(list.len(), 3);
        // Most recent first
        assert_eq!(list[0].name, "New Device");
        assert_eq!(list[1].name, "Old Device");
        // Never used last
        assert_eq!(list[2].name, "Never Used");

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_update_existing() {
        let path = temp_path();
        let mut store = ProfileStore::load(path.clone());

        store.add(make_profile("id1", "Original", 9600));

        // Update with same id
        let mut updated = make_profile("id1", "Updated Name", 115200);
        updated.parity = "odd".into();
        store.add(updated);

        assert_eq!(store.list().len(), 1);
        let p = store.get("id1").unwrap();
        assert_eq!(p.name, "Updated Name");
        assert_eq!(p.baud_rate, 115200);
        assert_eq!(p.parity, "odd");

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn test_load_nonexistent_file() {
        let path = std::env::temp_dir().join("bothwire-nonexistent-profiles-12345/profiles.json");
        let store = ProfileStore::load(path);
        assert!(store.list().is_empty());
    }

    #[test]
    fn a_bad_profile_does_not_lose_the_others() {
        // gh #384
        let path = temp_path();
        let good = make_profile("good", "Good", 9600);
        let list = serde_json::json!([good, {"id": "bad", "name": "Bad"}]);
        std::fs::write(&path, list.to_string()).unwrap();
        let store = ProfileStore::load(path.clone());
        assert_eq!(store.list(), std::slice::from_ref(&good));
        assert_eq!(store.problem().unwrap().lost, ["Bad"]);

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}

//! Settings storage core for BytwX (Phase-4 M4.1).
//!
//! Typed key/value store persisted as JSON. The D-Bus daemon
//! (`org.bytwx.Settings.v1`, zbus) is layered on top of this crate; the core
//! stays IPC-free and unit-testable (MODULES.md §1).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct Settings {
    /// namespace.key -> JSON-encoded value
    values: BTreeMap<String, serde_json::Value>,
}

impl Settings {
    pub fn get(&self, key: &str) -> Option<&serde_json::Value> {
        self.values.get(key)
    }

    pub fn set(&mut self, key: &str, value: serde_json::Value) {
        self.values.insert(key.to_string(), value);
    }

    pub fn remove(&mut self, key: &str) -> Option<serde_json::Value> {
        self.values.remove(key)
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.values.keys().map(|k| k.as_str())
    }

    /// Load from `path`; a missing file yields empty settings (first run).
    pub fn load(path: &Path) -> Result<Self, SettingsError> {
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(serde_json::from_str(&text)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(SettingsError::Io(e)),
        }
    }

    /// Persist atomically (write temp file, then rename). The store holds
    /// user preferences only (SECURITY.md §4: no secrets here), and is
    /// owner-read/write (0600) so other local users cannot read it.
    pub fn save(&self, path: &Path) -> Result<(), SettingsError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp: PathBuf = path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

#[derive(Debug)]
pub enum SettingsError {
    Io(std::io::Error),
    Format(serde_json::Error),
}

impl std::fmt::Display for SettingsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SettingsError::Io(e) => write!(f, "io error: {e}"),
            SettingsError::Format(e) => write!(f, "format error: {e}"),
        }
    }
}

impl std::error::Error for SettingsError {}

impl From<std::io::Error> for SettingsError {
    fn from(e: std::io::Error) -> Self {
        SettingsError::Io(e)
    }
}

impl From<serde_json::Error> for SettingsError {
    fn from(e: serde_json::Error) -> Self {
        SettingsError::Format(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_get_roundtrip() {
        let mut s = Settings::default();
        s.set("theme.mode", serde_json::json!("dark"));
        assert_eq!(s.get("theme.mode"), Some(&serde_json::json!("dark")));
    }

    #[test]
    fn save_and_load_roundtrip() {
        let dir = std::env::temp_dir().join(format!("bytwx-settings-test-{}", std::process::id()));
        let path = dir.join("settings.json");
        let mut s = Settings::default();
        s.set("theme.accent", serde_json::json!("teal"));
        s.save(&path).unwrap();
        let loaded = Settings::load(&path).unwrap();
        assert_eq!(s, loaded);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_file_is_first_run() {
        let s = Settings::load(Path::new("/nonexistent/bytwx/settings.json")).unwrap();
        assert_eq!(s, Settings::default());
    }

    #[cfg(unix)]
    #[test]
    fn saved_file_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("bytwx-settings-perm-{}", std::process::id()));
        let path = dir.join("settings.json");
        Settings::default().save(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "SECURITY.md §2: owner read/write only");
        std::fs::remove_dir_all(&dir).ok();
    }
}

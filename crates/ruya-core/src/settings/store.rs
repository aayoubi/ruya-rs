use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::raw::{RawSettings, normalize};
use super::{AppSettings, HotkeyMigration, json};

/// Settings as the C# app writes them (see [`super`]).
pub fn to_json(settings: &AppSettings) -> String {
    json::to_string(settings)
}

/// Reads a settings file's text: migrates legacy hotkeys, repairs what is missing or out of range
/// and upgrades old default hotkeys. A JSON `null` gives the defaults; malformed JSON is an error.
pub fn from_json(text: &str) -> Result<AppSettings, serde_json::Error> {
    let mut root: Value = serde_json::from_str(text.strip_prefix('\u{FEFF}').unwrap_or(text))?;
    if root.is_null() {
        return Ok(AppSettings::default());
    }
    migrate_legacy_hotkeys(&mut root);
    let raw = RawSettings::deserialize_value(root)?;
    Ok(HotkeyMigration::upgrade_defaults(normalize(raw)))
}

impl RawSettings {
    fn deserialize_value(v: Value) -> Result<RawSettings, serde_json::Error> {
        serde::Deserialize::deserialize(v)
    }
}

/// Settings saved before the toggle hotkeys had live/frozen/covered chords.
fn migrate_legacy_hotkeys(root: &mut Value) {
    let Some(h) = root.get("hotkeys").and_then(Value::as_object) else { return };
    let legacy = ["live", "frozen", "covered"].iter().any(|k| h.contains_key(*k));
    if !legacy || h.contains_key("toggleFreeze") || h.contains_key("toggleCover") {
        return;
    }
    let text = |k: &str| h.get(k).and_then(Value::as_str);
    let migrated = HotkeyMigration::from_legacy(text("live"), text("frozen"), text("covered"), text("clearInk"));
    root["hotkeys"] = serde_json::to_value(migrated).expect("hotkeys serialize");
}

/// Loads and saves [`AppSettings`] as JSON.
#[derive(Clone, Debug)]
pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `%APPDATA%\Ruya\settings.json`, given `%APPDATA%`.
    pub fn default_path(app_data: &Path) -> PathBuf {
        app_data.join("Ruya").join("settings.json")
    }

    /// Where settings lived before the app was renamed from Guckloch.
    pub fn legacy_path(app_data: &Path) -> PathBuf {
        app_data.join("Guckloch").join("settings.json")
    }

    /// Copies settings from the old location when the new one has none yet; the old file stays.
    pub fn adopt_legacy(legacy: &Path, path: &Path) -> io::Result<()> {
        if path.exists() || !legacy.exists() {
            return Ok(());
        }
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            fs::create_dir_all(dir)?;
        }
        fs::copy(legacy, path).map(|_| ())
    }

    /// Defaults when the file is missing; a corrupt file is moved to `.bak` and defaults are returned.
    pub fn load(&self) -> io::Result<AppSettings> {
        let bytes = match fs::read(&self.path) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(AppSettings::default()),
            Err(e) => return Err(e),
        };
        match from_json(&String::from_utf8_lossy(&bytes)) {
            Ok(s) => Ok(s),
            Err(_) => {
                fs::rename(&self.path, self.backup_path())?;
                Ok(AppSettings::default())
            }
        }
    }

    pub fn backup_path(&self) -> PathBuf {
        let mut p = self.path.clone().into_os_string();
        p.push(".bak");
        p.into()
    }

    /// Writes to a temp file then moves it into place, so a crash never leaves a half-written file.
    pub fn save(&self, settings: &AppSettings) -> io::Result<()> {
        if let Some(dir) = self.path.parent().filter(|d| !d.as_os_str().is_empty()) {
            fs::create_dir_all(dir)?;
        }
        let mut tmp = self.path.clone().into_os_string();
        tmp.push(".tmp");
        fs::write(&tmp, to_json(settings))?;
        fs::rename(&tmp, &self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_apps_round_trip() {
        let s = from_json(r#"{"hiddenApps":["MS-Teams.exe"," olk.exe ","ms-teams.exe",""],"hideWindowsNotifications":true}"#).unwrap();
        assert_eq!(s.hidden_apps, vec!["ms-teams.exe".to_string(), "olk.exe".to_string()]);
        assert!(s.hide_windows_notifications);
        let again = from_json(&to_json(&s)).unwrap();
        assert_eq!(again.hidden_apps, s.hidden_apps);
        assert!(again.hide_windows_notifications);
    }

    #[test]
    fn default_file_has_no_hidden_apps_keys() {
        let text = to_json(&AppSettings::default());
        assert!(!text.contains("hiddenApps") && !text.contains("hideWindowsNotifications"), "{text}");
    }
}

//! Loading and saving the config file, and the directories Switchboard owns.

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::model::Config;

/// Root for everything Switchboard stores: the config file and the
/// per-profile data directories.
pub fn data_root() -> Result<PathBuf> {
    dirs::data_dir()
        .map(|d| d.join("Switchboard"))
        .ok_or_else(|| Error::Unsupported("Finding the user data directory".into()))
}

/// The user's home folder, used as the starting directory for terminals.
pub fn home_dir() -> Option<PathBuf> {
    dirs::home_dir()
}

pub fn config_path(root: &Path) -> PathBuf {
    root.join("config.json")
}

/// A missing file is an empty config, which is the first-run state.
pub fn load(root: &Path) -> Result<Config> {
    let path = config_path(root);
    match fs::read_to_string(&path) {
        Ok(text) => Ok(serde_json::from_str(&text)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(e.into()),
    }
}

/// Writes to a temporary file and renames it over the old one, so a crash
/// mid-write cannot leave a half-written config behind.
pub fn save(root: &Path, config: &Config) -> Result<()> {
    fs::create_dir_all(root)?;
    let path = config_path(root);
    let tmp = root.join("config.json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(config)?)?;
    fs::rename(&tmp, &path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Profile;

    #[test]
    fn missing_file_loads_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path()).unwrap(), Config::default());
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = Config::default();
        cfg.upsert_profile(Profile::isolated("work", "Work", "#112233", dir.path()))
            .unwrap();
        cfg.upsert_profile(Profile::system_default("me", "Personal", "#445566"))
            .unwrap();
        save(dir.path(), &cfg).unwrap();
        assert_eq!(load(dir.path()).unwrap(), cfg);
        assert!(!dir.path().join("config.json.tmp").exists());
    }

    #[test]
    fn corrupt_file_is_an_error_not_a_silent_reset() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(config_path(dir.path()), "{not json").unwrap();
        assert!(matches!(load(dir.path()), Err(Error::Json(_))));
    }
}

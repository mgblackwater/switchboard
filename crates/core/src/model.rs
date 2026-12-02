//! Data model: profiles (one per Claude account), dev-container projects and
//! the config file that stores them.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// Operating system a command is being built for. Passed explicitly so the
/// macOS and Windows command builders can both be unit-tested on any host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Mac,
    Windows,
    Linux,
}

impl Os {
    pub fn current() -> Os {
        if cfg!(target_os = "macos") {
            Os::Mac
        } else if cfg!(target_os = "windows") {
            Os::Windows
        } else {
            Os::Linux
        }
    }
}

/// One Claude account.
///
/// A directory set to `None` means "use the application's normal location",
/// which is how an account you were already signed into before installing
/// Switchboard is represented. At most one profile may do that per directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    /// Slug used in file names, volume names and environment variables.
    pub id: String,
    /// Label shown in the UI and tray.
    pub name: String,
    /// Accent colour for the UI, as `#rrggbb`.
    #[serde(default = "default_color")]
    pub color: String,
    /// `--user-data-dir` for Claude Desktop.
    pub desktop_data_dir: Option<PathBuf>,
    /// `CLAUDE_CONFIG_DIR` for Claude Code.
    pub code_config_dir: Option<PathBuf>,
    /// Folder this profile's terminal windows open in. `None` uses
    /// [`Config::terminal_start_dir`], and failing that the home folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_dir: Option<PathBuf>,
}

fn default_color() -> String {
    "#6b7280".to_string()
}

impl Profile {
    /// A profile with its own Desktop and Claude Code directories under `base`.
    pub fn isolated(id: &str, name: &str, color: &str, base: &Path) -> Profile {
        let root = base.join("profiles").join(id);
        Profile {
            id: id.to_string(),
            name: name.to_string(),
            color: color.to_string(),
            desktop_data_dir: Some(root.join("desktop")),
            code_config_dir: Some(root.join("code")),
            start_dir: None,
        }
    }

    /// A profile that maps to the logins already on this machine.
    pub fn system_default(id: &str, name: &str, color: &str) -> Profile {
        Profile {
            id: id.to_string(),
            name: name.to_string(),
            color: color.to_string(),
            desktop_data_dir: None,
            code_config_dir: None,
            start_dir: None,
        }
    }

    pub fn validate(&self) -> Result<()> {
        validate_id(&self.id)?;
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > 40 || name.chars().any(char::is_control) {
            return Err(Error::Invalid(
                "Profile name must be 1-40 characters with no control characters".into(),
            ));
        }
        let c = self.color.as_bytes();
        if c.len() != 7 || c[0] != b'#' || !c[1..].iter().all(u8::is_ascii_hexdigit) {
            return Err(Error::Invalid("Colour must look like #1a2b3c".into()));
        }
        for dir in [&self.desktop_data_dir, &self.code_config_dir]
            .into_iter()
            .flatten()
        {
            if !dir.is_absolute() {
                return Err(Error::Invalid(format!(
                    "Profile directory must be an absolute path: {}",
                    dir.display()
                )));
            }
        }
        if let Some(dir) = &self.start_dir {
            validate_start_dir(dir)?;
        }
        Ok(())
    }
}

/// A terminal start folder must be absolute. Whether it exists is checked
/// when it is chosen and again each time a terminal opens, because a folder
/// can disappear later (a renamed folder, an unplugged drive).
pub fn validate_start_dir(dir: &Path) -> Result<()> {
    if dir.is_absolute() {
        Ok(())
    } else {
        Err(Error::Invalid(format!(
            "Start folder must be an absolute path: {}",
            dir.display()
        )))
    }
}

/// Ids end up in shell scripts, Docker volume names and file names, so they
/// are restricted to a conservative slug.
pub fn validate_id(id: &str) -> Result<()> {
    let ok = !id.is_empty()
        && id.len() <= 32
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !id.starts_with('-')
        && !id.ends_with('-');
    if ok {
        Ok(())
    } else {
        Err(Error::Invalid(format!(
            "Id '{id}' must be 1-32 characters of a-z, 0-9 or '-', and not start or end with '-'"
        )))
    }
}

/// Turns a display name into an id, e.g. "Work (Acme)" -> "work-acme".
pub fn slugify(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-');
    let mut s: String = trimmed.chars().take(32).collect();
    while s.ends_with('-') {
        s.pop();
    }
    s
}

/// A repository whose dev container is tied to one profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub profile_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TerminalApp {
    /// Terminal.app on macOS; Windows Terminal if installed, else PowerShell.
    #[default]
    Default,
    Iterm,
    Ghostty,
    Wezterm,
    Kitty,
    Alacritty,
    /// The Herdr desktop app: a space per profile, through `herdr-app do`.
    Herdr,
    /// Herdr's terminal app: a new workspace, through the `herdr` command.
    HerdrTui,
    WindowsTerminal,
    Powershell,
    /// The user's own command line, see [`Config::terminal_command`].
    Custom,
}

/// Which terminal to open, and the custom command if that is the choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalChoice<'a> {
    pub app: TerminalApp,
    pub custom: Option<&'a str>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub profiles: Vec<Profile>,
    #[serde(default)]
    pub projects: Vec<Project>,
    #[serde(default)]
    pub terminal: TerminalApp,
    /// Command line used when `terminal` is `Custom`. It is run by `sh -c`
    /// (PowerShell on Windows) with the session described in environment
    /// variables such as `SWITCHBOARD_SCRIPT`.
    #[serde(default)]
    pub terminal_command: Option<String>,
    /// Overrides auto-detection of the Claude Desktop app.
    #[serde(default)]
    pub desktop_app_path: Option<PathBuf>,
    /// Folders the user added so tools installed in unusual places are found.
    #[serde(default)]
    pub tool_dirs: Vec<PathBuf>,
    /// Folder terminal windows open in, unless the profile sets its own.
    /// `None` means the home folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_start_dir: Option<PathBuf>,
}

impl Config {
    pub fn terminal_choice(&self) -> TerminalChoice<'_> {
        TerminalChoice {
            app: self.terminal,
            custom: self.terminal_command.as_deref(),
        }
    }

    /// Finds a profile by id, or failing that by name, ignoring case. This
    /// is what the command line uses, so `Work` and `work` both match.
    pub fn find_profile(&self, key: &str) -> Result<&Profile> {
        let wanted = key.trim().to_lowercase();
        self.profiles
            .iter()
            .find(|p| p.id == wanted)
            .or_else(|| {
                self.profiles
                    .iter()
                    .find(|p| p.name.to_lowercase() == wanted)
            })
            .ok_or_else(|| Error::NotFound(format!("profile '{key}'")))
    }

    pub fn find_project(&self, key: &str) -> Result<&Project> {
        let wanted = key.trim().to_lowercase();
        self.projects
            .iter()
            .find(|p| p.id == wanted)
            .or_else(|| {
                self.projects
                    .iter()
                    .find(|p| p.name.to_lowercase() == wanted)
            })
            .ok_or_else(|| Error::NotFound(format!("project '{key}'")))
    }

    pub fn profile(&self, id: &str) -> Result<&Profile> {
        self.profiles
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| Error::NotFound(format!("profile '{id}'")))
    }

    pub fn project(&self, id: &str) -> Result<&Project> {
        self.projects
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| Error::NotFound(format!("project '{id}'")))
    }

    /// Adds a profile or replaces the one with the same id.
    pub fn upsert_profile(&mut self, profile: Profile) -> Result<()> {
        profile.validate()?;
        let mut next = self.profiles.clone();
        match next.iter_mut().find(|p| p.id == profile.id) {
            Some(existing) => *existing = profile,
            None => next.push(profile),
        }
        check_no_shared_dirs(&next)?;
        self.profiles = next;
        Ok(())
    }

    /// Removes a profile. Refuses while a project still points at it, so a
    /// container never ends up bound to an account that no longer exists.
    pub fn remove_profile(&mut self, id: &str) -> Result<Profile> {
        if let Some(project) = self.projects.iter().find(|p| p.profile_id == id) {
            return Err(Error::Invalid(format!(
                "Project '{}' still uses this profile. Remove or reassign it first.",
                project.name
            )));
        }
        let idx = self
            .profiles
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| Error::NotFound(format!("profile '{id}'")))?;
        Ok(self.profiles.remove(idx))
    }

    pub fn upsert_project(&mut self, project: Project) -> Result<()> {
        validate_id(&project.id)?;
        self.profile(&project.profile_id)?;
        if !project.path.is_absolute() {
            return Err(Error::Invalid("Project path must be absolute".into()));
        }
        match self.projects.iter_mut().find(|p| p.id == project.id) {
            Some(existing) => *existing = project,
            None => self.projects.push(project),
        }
        Ok(())
    }

    pub fn remove_project(&mut self, id: &str) -> Result<Project> {
        let idx = self
            .projects
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| Error::NotFound(format!("project '{id}'")))?;
        Ok(self.projects.remove(idx))
    }

    /// An id derived from `name` that no profile uses yet.
    pub fn free_profile_id(&self, name: &str) -> String {
        free_id(name, "profile", |id| {
            self.profiles.iter().any(|p| p.id == id)
        })
    }

    pub fn free_project_id(&self, name: &str) -> String {
        free_id(name, "project", |id| {
            self.projects.iter().any(|p| p.id == id)
        })
    }
}

fn free_id(name: &str, fallback: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut base = slugify(name);
    if base.is_empty() {
        base = fallback.to_string();
    }
    if !taken(&base) {
        return base;
    }
    for n in 2.. {
        let suffix = format!("-{n}");
        let keep = 32usize.saturating_sub(suffix.len());
        let stem: String = base.chars().take(keep).collect();
        let candidate = format!("{}{suffix}", stem.trim_end_matches('-'));
        if !taken(&candidate) {
            return candidate;
        }
    }
    unreachable!()
}

/// Two profiles sharing a directory would share a login, which defeats the
/// point of the tool. `None` (the app's default location) counts as a
/// directory for this check.
fn check_no_shared_dirs(profiles: &[Profile]) -> Result<()> {
    for (i, a) in profiles.iter().enumerate() {
        for b in &profiles[i + 1..] {
            if a.desktop_data_dir == b.desktop_data_dir {
                return Err(Error::Invalid(format!(
                    "Profiles '{}' and '{}' would share the same Claude Desktop login",
                    a.name, b.name
                )));
            }
            if a.code_config_dir == b.code_config_dir {
                return Err(Error::Invalid(format!(
                    "Profiles '{}' and '{}' would share the same Claude Code login",
                    a.name, b.name
                )));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(r"C:\sb")
        } else {
            PathBuf::from("/sb")
        }
    }

    #[test]
    fn ids_are_strict_slugs() {
        for good in ["work", "a", "work-2", "x1"] {
            assert!(validate_id(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "Work",
            "a b",
            "-a",
            "a-",
            "a_b",
            "a/b",
            "a;b",
            "$(x)",
            &"a".repeat(33),
        ] {
            assert!(validate_id(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn slugify_makes_valid_ids() {
        assert_eq!(slugify("Work (Acme)"), "work-acme");
        assert_eq!(slugify("  Personal  "), "personal");
        assert_eq!(slugify("!!!"), "");
        let long = slugify(&"ab ".repeat(40));
        assert!(validate_id(&long).is_ok());
    }

    #[test]
    fn two_profiles_cannot_share_a_login() {
        let mut cfg = Config::default();
        cfg.upsert_profile(Profile::system_default("personal", "Personal", "#112233"))
            .unwrap();
        let err = cfg
            .upsert_profile(Profile::system_default("work", "Work", "#112233"))
            .unwrap_err();
        assert!(err.to_string().contains("share"));
        assert_eq!(cfg.profiles.len(), 1, "failed insert must not be kept");
        cfg.upsert_profile(Profile::isolated("work", "Work", "#112233", &base()))
            .unwrap();
        assert_eq!(cfg.profiles.len(), 2);
    }

    #[test]
    fn profile_in_use_cannot_be_removed() {
        let mut cfg = Config::default();
        cfg.upsert_profile(Profile::isolated("work", "Work", "#112233", &base()))
            .unwrap();
        cfg.upsert_project(Project {
            id: "api".into(),
            name: "API".into(),
            path: base().join("api"),
            profile_id: "work".into(),
        })
        .unwrap();
        assert!(cfg.remove_profile("work").is_err());
        cfg.remove_project("api").unwrap();
        cfg.remove_profile("work").unwrap();
    }

    #[test]
    fn project_needs_known_profile() {
        let mut cfg = Config::default();
        let err = cfg.upsert_project(Project {
            id: "api".into(),
            name: "API".into(),
            path: base().join("api"),
            profile_id: "ghost".into(),
        });
        assert!(err.is_err());
    }

    #[test]
    fn free_ids_do_not_collide() {
        let mut cfg = Config::default();
        assert_eq!(cfg.free_profile_id("Work"), "work");
        cfg.upsert_profile(Profile::isolated("work", "Work", "#112233", &base()))
            .unwrap();
        assert_eq!(cfg.free_profile_id("Work"), "work-2");
        assert_eq!(cfg.free_profile_id("???"), "profile");
    }

    #[test]
    fn rejects_bad_colour_and_relative_dirs() {
        let mut p = Profile::isolated("work", "Work", "red", &base());
        assert!(p.validate().is_err());
        p.color = "#aabbcc".into();
        assert!(p.validate().is_ok());
        p.code_config_dir = Some(PathBuf::from("relative/dir"));
        assert!(p.validate().is_err());
    }

    #[test]
    fn start_dir_must_be_absolute() {
        let mut p = Profile::isolated("work", "Work", "#aabbcc", &base());
        p.start_dir = Some(base().join("repos"));
        assert!(p.validate().is_ok());
        p.start_dir = Some(PathBuf::from("repos"));
        assert!(p.validate().is_err());
    }

    /// Settings files written before start folders existed still load, and
    /// unset folders are not written out, so the file stays as it was.
    #[test]
    fn start_dirs_are_optional_in_the_config_file() {
        let old = r##"{"profiles":[{"id":"work","name":"Work","color":"#112233",
            "desktop_data_dir":null,"code_config_dir":null}],"projects":[]}"##;
        let config: Config = serde_json::from_str(old).unwrap();
        assert_eq!(config.terminal_start_dir, None);
        assert_eq!(config.profiles[0].start_dir, None);
        let text = serde_json::to_string(&config).unwrap();
        assert!(!text.contains("start_dir"), "{text}");

        let mut config = config;
        config.terminal_start_dir = Some(base().join("dev"));
        config.profiles[0].start_dir = Some(base().join("work"));
        let back: Config = serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
        assert_eq!(back, config);
    }
}

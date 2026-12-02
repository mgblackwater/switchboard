//! Launching Claude Desktop once per profile.
//!
//! Claude Desktop is an Electron app, and Electron keeps its login, history
//! and settings in one "user data" directory. Starting the app with
//! `--user-data-dir=<dir>` gives a second, independent instance. This is a
//! property of Electron rather than a documented Claude feature, so an app
//! update could change it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::command::CommandSpec;
use crate::error::{Error, Result};
use crate::model::{Config, Os, Profile};

const USER_DATA_FLAG: &str = "--user-data-dir=";

/// Builds the command that opens Claude Desktop for `profile`.
///
/// `app` is the `.app` bundle on macOS or `Claude.exe` on Windows.
pub fn launch_spec(os: Os, profile: &Profile, app: &Path) -> Result<CommandSpec> {
    let app = app.to_string_lossy().into_owned();
    match os {
        Os::Mac => {
            let mut spec = CommandSpec::new("open");
            if profile.desktop_data_dir.is_some() {
                // -n: start a new instance even though Claude is already open.
                spec = spec.arg("-n");
            }
            spec = spec.args(["-a", &app]);
            // Claude Code sessions started from inside Desktop read
            // CLAUDE_CONFIG_DIR, so the Code login has to follow the profile
            // too or work sessions would use the default ~/.claude.
            if let Some(code) = &profile.code_config_dir {
                spec = spec.args([
                    "--env".to_string(),
                    format!("CLAUDE_CONFIG_DIR={}", code.display()),
                ]);
            }
            if let Some(data) = &profile.desktop_data_dir {
                spec = spec.args([
                    "--args".to_string(),
                    format!("{USER_DATA_FLAG}{}", data.display()),
                ]);
            }
            Ok(spec)
        }
        Os::Windows => {
            let mut spec = CommandSpec::new(app);
            if let Some(data) = &profile.desktop_data_dir {
                spec = spec.arg(format!("{USER_DATA_FLAG}{}", data.display()));
            }
            if let Some(code) = &profile.code_config_dir {
                spec = spec.env("CLAUDE_CONFIG_DIR", code.to_string_lossy());
            }
            Ok(spec)
        }
        Os::Linux => Err(Error::Unsupported("Launching Claude Desktop".into())),
    }
}

/// Creates the profile's directories, then starts Claude Desktop.
pub fn launch(os: Os, config: &Config, profile: &Profile) -> Result<()> {
    let app = match &config.desktop_app_path {
        Some(path) => path.clone(),
        None => detect_app(os).ok_or_else(|| Error::MissingTool {
            tool: "Claude Desktop".into(),
            hint: "Install it, or set its location in Settings.".into(),
        })?,
    };
    for dir in [&profile.desktop_data_dir, &profile.code_config_dir]
        .into_iter()
        .flatten()
    {
        std::fs::create_dir_all(dir)?;
    }
    launch_spec(os, profile, &app)?.spawn_detached()?;
    Ok(())
}

/// Best-effort search for the installed app.
pub fn detect_app(os: Os) -> Option<PathBuf> {
    match os {
        Os::Mac => {
            let mut candidates = vec![PathBuf::from("/Applications/Claude.app")];
            if let Some(home) = dirs::home_dir() {
                candidates.push(home.join("Applications/Claude.app"));
            }
            candidates.into_iter().find(|p| p.exists())
        }
        Os::Windows => {
            let local = dirs::data_local_dir()?;
            let direct = local.join("AnthropicClaude").join("claude.exe");
            if direct.is_file() {
                return Some(direct);
            }
            find_exe(&local.join("AnthropicClaude"), 2).or_else(windows_store_app)
        }
        Os::Linux => None,
    }
}

/// Store (MSIX) installs live under a versioned folder that only the package
/// manager knows, so ask PowerShell where it is.
fn windows_store_app() -> Option<PathBuf> {
    let out = CommandSpec::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "(Get-AppxPackage -Name '*Claude*' | Select-Object -First 1).InstallLocation",
        ])
        .run()
        .ok()?;
    let location = out.trim();
    if location.is_empty() {
        return None;
    }
    find_exe(Path::new(location), 3)
}

/// Finds `claude.exe` under `dir`, at most `depth` levels down.
fn find_exe(dir: &Path, depth: usize) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            subdirs.push(path);
        } else if path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("claude.exe"))
        {
            return Some(path);
        }
    }
    if depth == 0 {
        return None;
    }
    // Newest version folder first.
    subdirs.sort();
    subdirs
        .into_iter()
        .rev()
        .find_map(|d| find_exe(&d, depth - 1))
}

/// Works out which profiles have a Desktop window open, from process
/// command lines.
///
/// Electron starts many helper processes per instance. Helpers carry a
/// `--type=` flag and the main process does not, which is the only reliable
/// way to tell them apart.
pub fn running_profiles(
    os: Os,
    profiles: &[Profile],
    command_lines: &[Vec<String>],
) -> BTreeSet<String> {
    let mut running = BTreeSet::new();
    for cmd in command_lines {
        if cmd.is_empty() || cmd.iter().any(|a| a.starts_with("--type=")) {
            continue;
        }
        if !is_desktop_binary(os, &cmd[0]) {
            continue;
        }
        let data_dir = cmd.iter().find_map(|a| a.strip_prefix(USER_DATA_FLAG));
        let hit = profiles
            .iter()
            .find(|p| match (&p.desktop_data_dir, data_dir) {
                (Some(dir), Some(arg)) => same_path(os, &dir.to_string_lossy(), arg),
                (None, None) => true,
                _ => false,
            });
        if let Some(profile) = hit {
            running.insert(profile.id.clone());
        }
    }
    running
}

/// The Claude Code CLI is also called `claude`, so match on the app's
/// install location and not only the file name.
fn is_desktop_binary(os: Os, exe: &str) -> bool {
    match os {
        Os::Mac => exe.contains("Claude.app/Contents/MacOS/Claude"),
        Os::Windows => {
            let lower = exe.to_ascii_lowercase().replace('/', "\\");
            lower.ends_with("\\claude.exe")
                && (lower.contains("\\anthropicclaude\\") || lower.contains("\\windowsapps\\"))
        }
        Os::Linux => false,
    }
}

pub(crate) fn same_path(os: Os, a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        let s = s.trim().trim_matches('"');
        let s = if os == Os::Windows {
            s.replace('/', "\\").to_lowercase()
        } else {
            s.to_string()
        };
        s.trim_end_matches(['/', '\\']).to_string()
    };
    norm(a) == norm(b)
}

/// Reads live process command lines and reports which profiles are open.
pub fn detect_running(os: Os, profiles: &[Profile]) -> BTreeSet<String> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always),
    );
    let command_lines: Vec<Vec<String>> = system
        .processes()
        .values()
        .map(|p| {
            p.cmd()
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        })
        .collect();
    running_profiles(os, profiles, &command_lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work() -> Profile {
        Profile {
            id: "work".into(),
            name: "Work".into(),
            color: "#112233".into(),
            desktop_data_dir: Some(PathBuf::from("/data/My Profiles/work/desktop")),
            code_config_dir: Some(PathBuf::from("/data/My Profiles/work/code")),
            start_dir: None,
        }
    }

    fn personal() -> Profile {
        Profile::system_default("me", "Personal", "#445566")
    }

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn mac_isolated_profile_gets_new_instance_with_both_dirs() {
        let spec = launch_spec(Os::Mac, &work(), Path::new("/Applications/Claude.app")).unwrap();
        assert_eq!(spec.program, "open");
        assert_eq!(
            spec.args,
            strings(&[
                "-n",
                "-a",
                "/Applications/Claude.app",
                "--env",
                "CLAUDE_CONFIG_DIR=/data/My Profiles/work/code",
                "--args",
                "--user-data-dir=/data/My Profiles/work/desktop",
            ])
        );
    }

    #[test]
    fn mac_default_profile_opens_the_normal_app() {
        let spec =
            launch_spec(Os::Mac, &personal(), Path::new("/Applications/Claude.app")).unwrap();
        assert_eq!(spec.args, strings(&["-a", "/Applications/Claude.app"]));
        assert!(spec.env.is_empty());
    }

    #[test]
    fn windows_passes_flag_and_env() {
        let mut p = work();
        p.desktop_data_dir = Some(PathBuf::from(r"C:\sb\work\desktop"));
        p.code_config_dir = Some(PathBuf::from(r"C:\sb\work\code"));
        let exe = r"C:\Users\w\AppData\Local\AnthropicClaude\claude.exe";
        let spec = launch_spec(Os::Windows, &p, Path::new(exe)).unwrap();
        assert_eq!(spec.program, exe);
        assert_eq!(spec.args, strings(&[r"--user-data-dir=C:\sb\work\desktop"]));
        assert_eq!(
            spec.env,
            vec![(
                "CLAUDE_CONFIG_DIR".to_string(),
                r"C:\sb\work\code".to_string()
            )]
        );
    }

    #[test]
    fn linux_is_refused() {
        assert!(launch_spec(Os::Linux, &work(), Path::new("/x")).is_err());
    }

    #[test]
    fn running_detection_ignores_helpers_and_the_cli() {
        let bin = "/Applications/Claude.app/Contents/MacOS/Claude";
        let cmds = vec![
            // default instance, main process
            strings(&[bin]),
            // work instance, main process
            strings(&[bin, "--user-data-dir=/data/My Profiles/work/desktop"]),
            // helper for some other profile: must not count
            strings(&[bin, "--type=renderer", "--user-data-dir=/data/other"]),
            // Claude Code CLI: not the desktop app
            strings(&["/Users/w/.local/bin/claude"]),
        ];
        let running = running_profiles(Os::Mac, &[work(), personal()], &cmds);
        assert_eq!(running.into_iter().collect::<Vec<_>>(), vec!["me", "work"]);
    }

    #[test]
    fn running_detection_reports_only_open_profiles() {
        let bin = "/Applications/Claude.app/Contents/MacOS/Claude";
        let cmds = vec![strings(&[
            bin,
            "--user-data-dir=/data/My Profiles/work/desktop/",
        ])];
        let running = running_profiles(Os::Mac, &[work(), personal()], &cmds);
        assert_eq!(running.into_iter().collect::<Vec<_>>(), vec!["work"]);
    }

    #[test]
    fn windows_paths_compare_case_insensitively() {
        let mut p = work();
        p.desktop_data_dir = Some(PathBuf::from(r"C:\SB\Work\desktop"));
        let cmds = vec![strings(&[
            r"C:\Users\w\AppData\Local\AnthropicClaude\app-1.2\claude.exe",
            r"--user-data-dir=c:\sb\work\desktop",
        ])];
        assert!(running_profiles(Os::Windows, &[p], &cmds).contains("work"));
        let cli = vec![strings(&[r"C:\Users\w\.local\bin\claude.exe"])];
        assert!(running_profiles(Os::Windows, &[personal()], &cli).is_empty());
    }

    #[test]
    fn find_exe_prefers_newest_version_folder() {
        let dir = tempfile::tempdir().unwrap();
        for v in ["app-1.0.0", "app-1.2.0"] {
            std::fs::create_dir(dir.path().join(v)).unwrap();
            std::fs::write(dir.path().join(v).join("Claude.exe"), "").unwrap();
        }
        let found = find_exe(dir.path(), 2).unwrap();
        assert!(found.to_string_lossy().contains("app-1.2.0"));
    }
}

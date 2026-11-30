//! Opening a terminal window that is already pointed at one profile.
//!
//! Claude Code keeps its login and settings in `CLAUDE_CONFIG_DIR`. Setting
//! that variable for the window is the whole trick: every `claude` started
//! in it uses the profile's account.

use std::path::Path;

use crate::command::CommandSpec;
use crate::env::find_in_path;
use crate::error::{Error, Result};
use crate::model::{Os, Profile, TerminalApp};
use crate::quote;

/// What the new terminal window should do.
#[derive(Debug, Clone, Default)]
pub struct Session<'a> {
    /// Directory to start in.
    pub cwd: Option<&'a Path>,
    /// Extra environment variables, beyond the profile's own.
    pub env: Vec<(&'a str, String)>,
    /// Command line to run once the window opens. This is inserted into the
    /// shell script as-is, so callers must build it from quoted parts.
    pub run: Option<String>,
}

/// POSIX shell lines that select `profile`, for macOS and Linux.
pub fn posix_script(profile: &Profile, session: &Session) -> String {
    let mut parts = Vec::new();
    if let Some(cwd) = session.cwd {
        parts.push(format!("cd {}", quote::sh(&cwd.to_string_lossy())));
    }
    match &profile.code_config_dir {
        Some(dir) => parts.push(format!(
            "export CLAUDE_CONFIG_DIR={}",
            quote::sh(&dir.to_string_lossy())
        )),
        // The default profile must not inherit another profile's directory.
        None => parts.push("unset CLAUDE_CONFIG_DIR".to_string()),
    }
    parts.push(format!(
        "export SWITCHBOARD_PROFILE={}",
        quote::sh(&profile.id)
    ));
    for (key, value) in &session.env {
        parts.push(format!("export {key}={}", quote::sh(value)));
    }
    if let Some(run) = &session.run {
        parts.push(run.clone());
    }
    parts.join(" && ")
}

/// The same for PowerShell on Windows.
pub fn powershell_script(profile: &Profile, session: &Session) -> String {
    let mut parts = Vec::new();
    match &profile.code_config_dir {
        Some(dir) => parts.push(format!(
            "$env:CLAUDE_CONFIG_DIR = {}",
            quote::powershell(&dir.to_string_lossy())
        )),
        None => parts
            .push("Remove-Item Env:CLAUDE_CONFIG_DIR -ErrorAction SilentlyContinue".to_string()),
    }
    parts.push(format!(
        "$env:SWITCHBOARD_PROFILE = {}",
        quote::powershell(&profile.id)
    ));
    for (key, value) in &session.env {
        parts.push(format!("$env:{key} = {}", quote::powershell(value)));
    }
    if let Some(cwd) = session.cwd {
        parts.push(format!(
            "Set-Location -LiteralPath {}",
            quote::powershell(&cwd.to_string_lossy())
        ));
    }
    parts.push(format!(
        "$Host.UI.RawUI.WindowTitle = {}",
        quote::powershell(&format!("Claude - {}", profile.name))
    ));
    if let Some(run) = &session.run {
        parts.push(run.clone());
    }
    parts.join("; ")
}

/// Builds the command that opens the terminal window.
///
/// `has_windows_terminal` is passed in so the choice can be tested.
pub fn open_spec(
    os: Os,
    app: TerminalApp,
    profile: &Profile,
    session: &Session,
    has_windows_terminal: bool,
) -> Result<CommandSpec> {
    match os {
        Os::Mac => {
            let script = quote::applescript(&posix_script(profile, session));
            let spec = CommandSpec::new("osascript");
            Ok(match app {
                TerminalApp::Iterm => spec.args([
                    "-e".to_string(),
                    "tell application \"iTerm\"".to_string(),
                    "-e".to_string(),
                    "activate".to_string(),
                    "-e".to_string(),
                    "set w to (create window with default profile)".to_string(),
                    "-e".to_string(),
                    format!("tell current session of w to write text {script}"),
                    "-e".to_string(),
                    "end tell".to_string(),
                ]),
                _ => spec.args([
                    "-e".to_string(),
                    format!("tell application \"Terminal\" to do script {script}"),
                    "-e".to_string(),
                    "tell application \"Terminal\" to activate".to_string(),
                ]),
            })
        }
        Os::Windows => {
            let encoded = quote::powershell_encoded(&powershell_script(profile, session));
            let use_wt = match app {
                TerminalApp::WindowsTerminal => true,
                TerminalApp::Powershell => false,
                _ => has_windows_terminal,
            };
            Ok(if use_wt {
                CommandSpec::new("wt.exe").args([
                    "new-tab",
                    "powershell.exe",
                    "-NoExit",
                    "-EncodedCommand",
                    &encoded,
                ])
            } else {
                // `start` needs a (here empty) title before the program.
                CommandSpec::new("cmd.exe").args([
                    "/c",
                    "start",
                    "",
                    "powershell.exe",
                    "-NoExit",
                    "-EncodedCommand",
                    &encoded,
                ])
            })
        }
        Os::Linux => Err(Error::Unsupported("Opening a terminal window".into())),
    }
}

/// Opens a terminal for `profile`, creating its config directory first.
pub fn open(os: Os, app: TerminalApp, profile: &Profile, session: &Session) -> Result<()> {
    if let Some(dir) = &profile.code_config_dir {
        std::fs::create_dir_all(dir)?;
    }
    let has_wt = os == Os::Windows && find_in_path("wt", os).is_some();
    open_spec(os, app, profile, session, has_wt)?.spawn_detached()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn work() -> Profile {
        Profile {
            id: "work".into(),
            name: "Work".into(),
            color: "#112233".into(),
            desktop_data_dir: None,
            code_config_dir: Some(PathBuf::from("/data/it's mine/code")),
        }
    }

    fn personal() -> Profile {
        Profile::system_default("me", "Personal", "#445566")
    }

    #[test]
    fn posix_script_sets_profile_and_quotes_paths() {
        let cwd = PathBuf::from("/repos/my app");
        let session = Session {
            cwd: Some(&cwd),
            env: vec![],
            run: Some("claude".into()),
        };
        assert_eq!(
            posix_script(&work(), &session),
            r"cd '/repos/my app' && export CLAUDE_CONFIG_DIR='/data/it'\''s mine/code' && export SWITCHBOARD_PROFILE='work' && claude"
        );
    }

    #[test]
    fn default_profile_clears_inherited_config_dir() {
        let script = posix_script(&personal(), &Session::default());
        assert!(script.starts_with("unset CLAUDE_CONFIG_DIR"));
        let ps = powershell_script(&personal(), &Session::default());
        assert!(ps.starts_with("Remove-Item Env:CLAUDE_CONFIG_DIR"));
    }

    #[test]
    fn posix_script_survives_a_real_shell() {
        // Run the generated script through sh and check what it exported.
        let mut p = work();
        p.code_config_dir = Some(PathBuf::from("/tmp/a b/$(echo pwned)/it's"));
        let session = Session {
            run: Some("printf '%s' \"$CLAUDE_CONFIG_DIR\"".into()),
            ..Default::default()
        };
        let out = std::process::Command::new("sh")
            .args(["-c", &posix_script(&p, &session)])
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "/tmp/a b/$(echo pwned)/it's"
        );
    }

    #[test]
    fn mac_terminal_wraps_script_in_applescript() {
        let spec = open_spec(
            Os::Mac,
            TerminalApp::Default,
            &work(),
            &Session::default(),
            false,
        )
        .unwrap();
        assert_eq!(spec.program, "osascript");
        assert_eq!(spec.args[0], "-e");
        assert!(spec.args[1]
            .starts_with("tell application \"Terminal\" to do script \"export CLAUDE_CONFIG_DIR="));
        // The backslash from sh-quoting must be doubled for AppleScript.
        assert!(spec.args[1].contains(r"it'\\''s mine"));
        assert!(spec.args[1].ends_with('"'));
    }

    #[test]
    fn mac_iterm_uses_write_text() {
        let spec = open_spec(
            Os::Mac,
            TerminalApp::Iterm,
            &work(),
            &Session::default(),
            false,
        )
        .unwrap();
        assert!(spec.args.iter().any(|a| a == "tell application \"iTerm\""));
        assert!(spec
            .args
            .iter()
            .any(|a| a.starts_with("tell current session of w to write text \"")));
    }

    #[test]
    fn windows_prefers_windows_terminal_when_present() {
        let with = open_spec(
            Os::Windows,
            TerminalApp::Default,
            &work(),
            &Session::default(),
            true,
        )
        .unwrap();
        assert_eq!(with.program, "wt.exe");
        let without = open_spec(
            Os::Windows,
            TerminalApp::Default,
            &work(),
            &Session::default(),
            false,
        )
        .unwrap();
        assert_eq!(without.program, "cmd.exe");
        let forced = open_spec(
            Os::Windows,
            TerminalApp::Powershell,
            &work(),
            &Session::default(),
            true,
        )
        .unwrap();
        assert_eq!(forced.program, "cmd.exe");
    }

    #[test]
    fn windows_script_is_encoded_so_no_separator_leaks_to_wt() {
        let spec = open_spec(
            Os::Windows,
            TerminalApp::Default,
            &work(),
            &Session::default(),
            true,
        )
        .unwrap();
        let encoded = spec.args.last().unwrap();
        assert!(encoded
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+/=".contains(c)));
        assert!(!spec.args.iter().any(|a| a.contains(';')));
    }

    #[test]
    fn powershell_script_quotes_values() {
        let mut p = work();
        p.code_config_dir = Some(PathBuf::from(r"C:\Users\O'Brien\code"));
        let cwd = PathBuf::from(r"C:\repos\my app");
        let session = Session {
            cwd: Some(&cwd),
            env: vec![],
            run: Some("claude".into()),
        };
        let script = powershell_script(&p, &session);
        assert!(script.contains(r"$env:CLAUDE_CONFIG_DIR = 'C:\Users\O''Brien\code'"));
        assert!(script.contains(r"Set-Location -LiteralPath 'C:\repos\my app'"));
        assert!(script.ends_with("; claude"));
    }
}

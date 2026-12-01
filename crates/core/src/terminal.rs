//! Opening a terminal window that is already pointed at one profile.
//!
//! Claude Code keeps its login and settings in `CLAUDE_CONFIG_DIR`. Setting
//! that variable for the window is the whole trick: every `claude` started
//! in it uses the profile's account.

use std::path::{Path, PathBuf};

use crate::command::CommandSpec;
use crate::env::{find_in_path, program_name};
use crate::error::{Error, Result};
use crate::model::{Config, Os, Profile, TerminalApp, TerminalChoice};
use crate::quote;

/// The folder a profile's terminal window opens in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartDir {
    /// Where to start. `None` only when no home folder is known either.
    pub path: Option<PathBuf>,
    /// A configured start folder that was passed over because it no longer
    /// exists, so the user can be told why the window opened elsewhere.
    pub missing: Option<PathBuf>,
}

impl StartDir {
    /// A sentence for the user when a configured folder was missing.
    pub fn warning(&self) -> Option<String> {
        let missing = self.missing.as_ref()?;
        let opened = match &self.path {
            Some(path) => format!("opened in {}", path.display()),
            None => "opened in the default folder".to_string(),
        };
        Some(format!(
            "Start folder {} was not found, so the terminal {opened}.",
            missing.display()
        ))
    }
}

/// Picks the folder for a terminal window: the profile's own start folder,
/// then the app-wide one, then `home`. A folder that does not exist is
/// skipped rather than failing, because a terminal in the wrong folder is
/// still useful and the user is told about it.
///
/// `exists` is passed in so the choice can be tested without real folders.
pub fn start_dir(
    config: &Config,
    profile: &Profile,
    home: Option<&Path>,
    exists: impl Fn(&Path) -> bool,
) -> StartDir {
    let mut missing = None;
    for dir in [&profile.start_dir, &config.terminal_start_dir]
        .into_iter()
        .flatten()
    {
        if exists(dir) {
            return StartDir {
                path: Some(dir.clone()),
                missing,
            };
        }
        missing.get_or_insert_with(|| dir.clone());
    }
    StartDir {
        path: home.map(Path::to_path_buf),
        missing,
    }
}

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

/// The setup script followed by an interactive login shell, for terminals
/// that are started with a program to run. Without the trailing shell the
/// window would close as soon as the script, or Claude Code, finished.
pub fn posix_script_then_shell(profile: &Profile, session: &Session) -> String {
    format!(
        "{}; exec \"${{SHELL:-/bin/zsh}}\" -l",
        posix_script(profile, session)
    )
}

/// Builds the command that opens the terminal window.
///
/// `has_windows_terminal` is passed in so the choice can be tested.
pub fn open_spec(
    os: Os,
    choice: TerminalChoice,
    profile: &Profile,
    session: &Session,
    has_windows_terminal: bool,
) -> Result<CommandSpec> {
    if choice.app == TerminalApp::Custom {
        return custom_spec(os, choice.custom, profile, session);
    }
    if choice.app == TerminalApp::Herdr {
        return Ok(herdr_app_spec(os, profile, session, "hc", 0));
    }
    if choice.app == TerminalApp::HerdrTui {
        // The terminal app takes two commands (create, then run), see `open_in_herdr`.
        return Ok(herdr_create_spec(os, profile, session));
    }
    match os {
        Os::Mac => {
            // Terminals launched with a program get: sh -lc "<script>; exec $SHELL".
            let program = |app: &str, before: &[&str]| {
                let mut spec = CommandSpec::new("open").args(["-na", app, "--args"]);
                spec = spec.args(before.iter().copied());
                spec.args([
                    "/bin/sh".to_string(),
                    "-lc".to_string(),
                    posix_script_then_shell(profile, session),
                ])
            };
            let script = quote::applescript(&posix_script(profile, session));
            Ok(match choice.app {
                TerminalApp::Ghostty => program("Ghostty", &["-e"]),
                TerminalApp::Wezterm => program("WezTerm", &["start", "--"]),
                TerminalApp::Kitty => program("kitty", &[]),
                TerminalApp::Alacritty => program("Alacritty", &["-e"]),
                TerminalApp::Iterm => CommandSpec::new("osascript").args([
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
                // Default, and Windows-only choices saved in a synced config.
                _ => CommandSpec::new("osascript").args([
                    "-e".to_string(),
                    format!("tell application \"Terminal\" to do script {script}"),
                    "-e".to_string(),
                    "tell application \"Terminal\" to activate".to_string(),
                ]),
            })
        }
        Os::Windows => {
            let encoded = quote::powershell_encoded(&powershell_script(profile, session));
            let shell = ["powershell.exe", "-NoExit", "-EncodedCommand", &encoded];
            Ok(match choice.app {
                TerminalApp::Wezterm => CommandSpec::new("wezterm.exe")
                    .args(["start", "--"])
                    .args(shell),
                TerminalApp::Alacritty => CommandSpec::new("alacritty.exe").arg("-e").args(shell),
                TerminalApp::Powershell => start_powershell(&shell),
                TerminalApp::WindowsTerminal => {
                    CommandSpec::new("wt.exe").arg("new-tab").args(shell)
                }
                _ if has_windows_terminal => CommandSpec::new("wt.exe").arg("new-tab").args(shell),
                _ => start_powershell(&shell),
            })
        }
        Os::Linux => Err(Error::Unsupported("Opening a terminal window".into())),
    }
}

/// `start` needs a (here empty) window title before the program.
fn start_powershell(shell: &[&str]) -> CommandSpec {
    CommandSpec::new("cmd.exe")
        .args(["/c", "start", ""])
        .args(shell.iter().copied())
}

/// The user's own launch command.
///
/// Nothing is pasted into the command text. The session is handed over in
/// environment variables, so a path with quotes or spaces cannot break the
/// command or turn into extra commands.
fn custom_spec(
    os: Os,
    template: Option<&str>,
    profile: &Profile,
    session: &Session,
) -> Result<CommandSpec> {
    let template = template
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| {
            Error::Invalid(
                "Custom terminal is selected but no command is set. Add one in Settings.".into(),
            )
        })?;
    let mut spec = match os {
        Os::Windows => {
            let script = powershell_script(profile, session);
            CommandSpec::new("powershell.exe")
                .args(["-NoProfile", "-Command", template])
                .env(
                    "SWITCHBOARD_SCRIPT_ENCODED",
                    quote::powershell_encoded(&script),
                )
                .env("SWITCHBOARD_SCRIPT", script)
        }
        _ => CommandSpec::new("/bin/sh")
            .args(["-c", template])
            .env(
                "SWITCHBOARD_SCRIPT",
                posix_script_then_shell(profile, session),
            )
            .env("SWITCHBOARD_COMMANDS", posix_script(profile, session)),
    };
    spec = spec
        .env("SWITCHBOARD_PROFILE", &profile.id)
        .env("SWITCHBOARD_PROFILE_NAME", &profile.name);
    if let Some(cwd) = session.cwd {
        spec = spec.env("SWITCHBOARD_CWD", cwd.to_string_lossy());
    }
    Ok(spec)
}

/// The Herdr desktop app keeps its terminals in a background service,
/// herdr-core, which is driven by the `hc` command. This starts a new
/// terminal there for the profile; the app shows it in its list.
///
/// `hc run` has no option for environment variables, so the terminal runs
/// a small shell line that sets the profile and then becomes the user's
/// own shell (or the requested command). `stamp` makes the name unique.
pub fn herdr_app_spec(
    os: Os,
    profile: &Profile,
    session: &Session,
    hc: &str,
    stamp: u64,
) -> CommandSpec {
    let mut spec = CommandSpec::new(hc).args(["run", "--bg"]);
    if let Some(cwd) = session.cwd {
        spec = spec.args(["--cwd".to_string(), cwd.to_string_lossy().into_owned()]);
    }
    // Names may be 1-32 characters of a-z 0-9 - _.
    let short: String = profile.id.chars().take(24).collect();
    spec = spec.args(["--name".to_string(), format!("{short}-{}", stamp % 100_000)]);
    // The terminal starts in the right folder already (--cwd).
    let setup = Session {
        cwd: None,
        env: session.env.clone(),
        run: None,
    };
    match os {
        Os::Windows => {
            let in_terminal = Session {
                run: session.run.clone(),
                ..setup
            };
            let encoded = quote::powershell_encoded(&powershell_script(profile, &in_terminal));
            spec.args(["powershell.exe", "-NoExit", "-EncodedCommand", &encoded])
        }
        _ => {
            let exports = posix_script(profile, &setup);
            let shell = "\"${SHELL:-/bin/zsh}\"";
            let then = match &session.run {
                // Through the user's own shell, so their PATH finds the command.
                Some(line) => format!("exec {shell} -lic {}", quote::sh(&format!("exec {line}"))),
                None => format!("exec {shell} -l"),
            };
            spec.args(["/bin/sh", "-c", &format!("{exports}; {then}")])
        }
    }
}

fn open_in_herdr_app(os: Os, profile: &Profile, session: &Session) -> Result<()> {
    let hc = ["hc", "herdr-core"]
        .into_iter()
        .find(|name| find_in_path(name, os).is_some())
        .map(|name| program_name(name, os))
        .ok_or_else(|| Error::MissingTool {
            tool: "hc (herdr-core)".into(),
            hint: "It is the command that comes with the Herdr app. Run `which hc` in a terminal, then add the folder it prints under Settings > Extra tool folders.".into(),
        })?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() % 100_000)
        .unwrap_or(0);
    herdr_app_spec(os, profile, session, &hc, stamp)
        .run()
        .map_err(|e| match e {
            Error::CommandFailed { detail, .. } => {
                Error::Invalid(format!("Herdr could not start the terminal. {detail}"))
            }
            other => other,
        })?;
    // Bring the app forward so the new terminal is in view. Best effort.
    if os == Os::Mac {
        let _ = CommandSpec::new("open")
            .args(["-a", "Herdr"])
            .spawn_detached();
    }
    Ok(())
}

/// Step one for Herdr's terminal app: a new workspace named after the profile. Herdr prints
/// a JSON description of what it created.
pub fn herdr_create_spec(os: Os, profile: &Profile, session: &Session) -> CommandSpec {
    let mut spec = CommandSpec::new(program_name("herdr", os)).args(["workspace", "create"]);
    if let Some(cwd) = session.cwd {
        spec = spec.args(["--cwd".to_string(), cwd.to_string_lossy().into_owned()]);
    }
    spec.args(["--label", &profile.name, "--focus"])
}

/// Reads the id of the new workspace's first pane from Herdr's reply.
pub fn parse_herdr_pane(reply: &str) -> Result<String> {
    let value: serde_json::Value = serde_json::from_str(reply.trim()).map_err(|_| {
        Error::Invalid(format!(
            "Herdr gave an answer that could not be read: {}",
            reply.trim()
        ))
    })?;
    value["result"]["root_pane"]["pane_id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            Error::Invalid("Herdr created a workspace but did not say which pane to use.".into())
        })
}

/// Step two for Herdr: type the profile's setup lines into that pane.
pub fn herdr_run_spec(os: Os, pane: &str, profile: &Profile, session: &Session) -> CommandSpec {
    // The workspace already starts in the right folder.
    let in_pane = Session {
        cwd: None,
        env: session.env.clone(),
        run: session.run.clone(),
    };
    let script = match os {
        Os::Windows => powershell_script(profile, &in_pane),
        _ => posix_script(profile, &in_pane),
    };
    CommandSpec::new(program_name("herdr", os)).args(["pane", "run", pane, &script])
}

fn open_in_herdr(os: Os, profile: &Profile, session: &Session) -> Result<()> {
    let hint = |e: Error| match e {
        Error::MissingTool { .. } => Error::MissingTool {
            tool: "herdr".into(),
            hint: "Install Herdr, or pick another terminal in Settings.".into(),
        },
        Error::CommandFailed { detail, .. } => Error::Invalid(format!(
            "Herdr did not accept the request. Is Herdr running? Start it and try again. ({detail})"
        )),
        other => other,
    };
    let reply = herdr_create_spec(os, profile, session)
        .run()
        .map_err(hint)?;
    let pane = parse_herdr_pane(&reply)?;
    herdr_run_spec(os, &pane, profile, session)
        .run()
        .map_err(hint)?;
    Ok(())
}

/// The terminals found on this computer, in the order they are offered.
/// The built-in one (Terminal, or PowerShell on Windows) is always there
/// and is what `Default` means.
pub fn installed(os: Os) -> Vec<TerminalApp> {
    let has_app = |bundle: &str| {
        let mut roots = vec![std::path::PathBuf::from("/Applications")];
        if let Some(home) = dirs::home_dir() {
            roots.push(home.join("Applications"));
        }
        roots.iter().any(|root| root.join(bundle).exists())
    };
    let mut found = vec![TerminalApp::Default];
    match os {
        Os::Mac => {
            for (app, bundle) in [
                (TerminalApp::Iterm, "iTerm.app"),
                (TerminalApp::Ghostty, "Ghostty.app"),
                (TerminalApp::Wezterm, "WezTerm.app"),
                (TerminalApp::Kitty, "kitty.app"),
                (TerminalApp::Alacritty, "Alacritty.app"),
            ] {
                if has_app(bundle) {
                    found.push(app);
                }
            }
        }
        Os::Windows => {
            for (app, exe) in [
                (TerminalApp::WindowsTerminal, "wt"),
                (TerminalApp::Powershell, "powershell"),
                (TerminalApp::Wezterm, "wezterm"),
                (TerminalApp::Alacritty, "alacritty"),
            ] {
                if find_in_path(exe, os).is_some() {
                    found.push(app);
                }
            }
        }
        Os::Linux => return found,
    }
    // The Herdr app is offered when either the app or its command is found.
    // If only the app is there, opening a terminal explains what is missing.
    let herdr_app = os == Os::Mac && has_app("Herdr.app");
    if herdr_app || find_in_path("hc", os).is_some() || find_in_path("herdr-core", os).is_some() {
        found.push(TerminalApp::Herdr);
    }
    if find_in_path("herdr", os).is_some() {
        found.push(TerminalApp::HerdrTui);
    }
    found
}

/// Opens a terminal for `profile`, creating its config directory first.
pub fn open(os: Os, choice: TerminalChoice, profile: &Profile, session: &Session) -> Result<()> {
    if let Some(dir) = &profile.code_config_dir {
        std::fs::create_dir_all(dir)?;
    }
    if matches!(choice.app, TerminalApp::Herdr | TerminalApp::HerdrTui) && os == Os::Linux {
        return Err(Error::Unsupported("Opening a terminal window".into()));
    }
    if choice.app == TerminalApp::Herdr {
        return open_in_herdr_app(os, profile, session);
    }
    if choice.app == TerminalApp::HerdrTui {
        return open_in_herdr(os, profile, session);
    }
    let has_wt = os == Os::Windows && find_in_path("wt", os).is_some();
    open_spec(os, choice, profile, session, has_wt)?.spawn_detached()?;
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
            start_dir: None,
        }
    }

    fn personal() -> Profile {
        Profile::system_default("me", "Personal", "#445566")
    }

    fn app(app: TerminalApp) -> TerminalChoice<'static> {
        TerminalChoice { app, custom: None }
    }

    /// A config with an app-wide start folder and `work()` with its own.
    fn start_dirs(app_wide: Option<&str>, own: Option<&str>) -> (Config, Profile) {
        let config = Config {
            terminal_start_dir: app_wide.map(PathBuf::from),
            ..Config::default()
        };
        let mut profile = work();
        profile.start_dir = own.map(PathBuf::from);
        (config, profile)
    }

    fn exists_only(dirs: &'static [&'static str]) -> impl Fn(&Path) -> bool {
        move |p| dirs.iter().any(|d| Path::new(d) == p)
    }

    #[test]
    fn start_dir_prefers_profile_then_app_then_home() {
        let home = Path::new("/home/me");
        let all = exists_only(&["/dev", "/work"]);

        let (config, profile) = start_dirs(Some("/dev"), Some("/work"));
        let got = start_dir(&config, &profile, Some(home), &all);
        assert_eq!(got.path.as_deref(), Some(Path::new("/work")));
        assert_eq!(got.warning(), None);

        let (config, profile) = start_dirs(Some("/dev"), None);
        let got = start_dir(&config, &profile, Some(home), &all);
        assert_eq!(got.path.as_deref(), Some(Path::new("/dev")));

        let (config, profile) = start_dirs(None, None);
        let got = start_dir(&config, &profile, Some(home), &all);
        assert_eq!(got.path.as_deref(), Some(home));
        assert_eq!(got.missing, None);
    }

    #[test]
    fn missing_start_dir_falls_back_and_says_so() {
        let home = Path::new("/home/me");

        // The profile's folder is gone: use the app-wide one.
        let (config, profile) = start_dirs(Some("/dev"), Some("/gone"));
        let got = start_dir(&config, &profile, Some(home), exists_only(&["/dev"]));
        assert_eq!(got.path.as_deref(), Some(Path::new("/dev")));
        assert_eq!(got.missing.as_deref(), Some(Path::new("/gone")));
        assert_eq!(
            got.warning().unwrap(),
            "Start folder /gone was not found, so the terminal opened in /dev."
        );

        // Both are gone: home, and the first missing one is named.
        let (config, profile) = start_dirs(Some("/also-gone"), Some("/gone"));
        let got = start_dir(&config, &profile, Some(home), exists_only(&[]));
        assert_eq!(got.path.as_deref(), Some(home));
        assert_eq!(got.missing.as_deref(), Some(Path::new("/gone")));

        // No home folder known either.
        let (config, profile) = start_dirs(Some("/gone"), None);
        let got = start_dir(&config, &profile, None, exists_only(&[]));
        assert_eq!(got.path, None);
        assert!(got
            .warning()
            .unwrap()
            .ends_with("opened in the default folder."));
    }

    #[test]
    fn windows_start_dir_with_spaces_is_quoted() {
        let cwd = PathBuf::from(r"D:\01.Work\Dev\my repos");
        let session = Session {
            cwd: Some(&cwd),
            env: vec![],
            run: Some("claude".into()),
        };
        assert!(powershell_script(&work(), &session)
            .contains(r"Set-Location -LiteralPath 'D:\01.Work\Dev\my repos'"));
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
            app(TerminalApp::Default),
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
            app(TerminalApp::Iterm),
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
            app(TerminalApp::Default),
            &work(),
            &Session::default(),
            true,
        )
        .unwrap();
        assert_eq!(with.program, "wt.exe");
        let without = open_spec(
            Os::Windows,
            app(TerminalApp::Default),
            &work(),
            &Session::default(),
            false,
        )
        .unwrap();
        assert_eq!(without.program, "cmd.exe");
        let forced = open_spec(
            Os::Windows,
            app(TerminalApp::Powershell),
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
            app(TerminalApp::Default),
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

    #[test]
    fn mac_program_terminals_keep_the_window_open() {
        for (choice, name, flag) in [
            (TerminalApp::Ghostty, "Ghostty", Some("-e")),
            (TerminalApp::Wezterm, "WezTerm", Some("--")),
            (TerminalApp::Kitty, "kitty", None),
            (TerminalApp::Alacritty, "Alacritty", Some("-e")),
        ] {
            let spec =
                open_spec(Os::Mac, app(choice), &work(), &Session::default(), false).unwrap();
            assert_eq!(spec.program, "open");
            assert_eq!(&spec.args[..3], ["-na", name, "--args"]);
            let n = spec.args.len();
            assert_eq!(&spec.args[n - 3..n - 1], ["/bin/sh", "-lc"]);
            if let Some(flag) = flag {
                assert_eq!(spec.args[n - 4], flag);
            }
            assert!(spec.args[n - 1].ends_with("; exec \"${SHELL:-/bin/zsh}\" -l"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn script_then_shell_runs_in_a_real_shell() {
        let session = Session {
            run: Some("printf '%s' \"$SWITCHBOARD_PROFILE\"".into()),
            ..Default::default()
        };
        let out = std::process::Command::new("sh")
            .args(["-c", &posix_script_then_shell(&work(), &session)])
            .env("SHELL", "true")
            .output()
            .unwrap();
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout), "work");
    }

    #[test]
    fn custom_command_gets_the_session_through_the_environment() {
        let cwd = PathBuf::from("/repos/it's \"here\"");
        let session = Session {
            cwd: Some(&cwd),
            env: vec![],
            run: Some("claude".into()),
        };
        let choice = TerminalChoice {
            app: TerminalApp::Custom,
            custom: Some("myterm -e sh -c \"$SWITCHBOARD_SCRIPT\""),
        };
        let spec = open_spec(Os::Mac, choice, &work(), &session, false).unwrap();
        assert_eq!(spec.program, "/bin/sh");
        // The template is passed through untouched; nothing is spliced in.
        assert_eq!(spec.args, ["-c", "myterm -e sh -c \"$SWITCHBOARD_SCRIPT\""]);
        let env: std::collections::HashMap<_, _> = spec.env.iter().cloned().collect();
        assert_eq!(env["SWITCHBOARD_CWD"], "/repos/it's \"here\"");
        assert_eq!(env["SWITCHBOARD_PROFILE"], "work");
        assert!(env["SWITCHBOARD_SCRIPT"].contains("&& claude; exec"));
    }

    #[cfg(unix)]
    #[test]
    fn custom_command_actually_runs_with_a_hostile_path() {
        // The template echoes the directory; the odd path must arrive intact.
        let cwd = PathBuf::from("/tmp/a b/$(echo pwned)/it's");
        let session = Session {
            cwd: Some(&cwd),
            ..Default::default()
        };
        let choice = TerminalChoice {
            app: TerminalApp::Custom,
            custom: Some("printf '%s' \"$SWITCHBOARD_CWD\""),
        };
        let spec = open_spec(Os::Mac, choice, &work(), &session, false).unwrap();
        assert_eq!(spec.run().unwrap(), "/tmp/a b/$(echo pwned)/it's");
    }

    #[test]
    fn custom_without_a_command_is_an_error() {
        for custom in [None, Some("   ")] {
            let choice = TerminalChoice {
                app: TerminalApp::Custom,
                custom,
            };
            assert!(open_spec(Os::Mac, choice, &work(), &Session::default(), false).is_err());
        }
    }

    #[test]
    fn windows_wezterm_and_custom() {
        let spec = open_spec(
            Os::Windows,
            app(TerminalApp::Wezterm),
            &work(),
            &Session::default(),
            true,
        )
        .unwrap();
        assert_eq!(spec.program, "wezterm.exe");
        assert_eq!(&spec.args[..3], ["start", "--", "powershell.exe"]);
        let choice = TerminalChoice {
            app: TerminalApp::Custom,
            custom: Some("myterm $env:SWITCHBOARD_SCRIPT_ENCODED"),
        };
        let spec = open_spec(Os::Windows, choice, &work(), &Session::default(), true).unwrap();
        assert_eq!(spec.program, "powershell.exe");
        assert!(spec
            .env
            .iter()
            .any(|(k, _)| k == "SWITCHBOARD_SCRIPT_ENCODED"));
    }

    #[test]
    fn mac_only_choice_on_windows_falls_back_to_default() {
        let spec = open_spec(
            Os::Windows,
            app(TerminalApp::Iterm),
            &work(),
            &Session::default(),
            true,
        )
        .unwrap();
        assert_eq!(spec.program, "wt.exe");
    }

    #[test]
    fn herdr_creates_a_workspace_then_runs_the_setup_in_its_pane() {
        let cwd = PathBuf::from("/repos/my app");
        let session = Session {
            cwd: Some(&cwd),
            env: vec![],
            run: Some("claude".into()),
        };
        let create = herdr_create_spec(Os::Mac, &work(), &session);
        assert_eq!(create.program, "herdr");
        assert_eq!(
            create.args,
            [
                "workspace",
                "create",
                "--cwd",
                "/repos/my app",
                "--label",
                "Work",
                "--focus"
            ]
        );

        let reply = r#"{"id":"1","result":{"workspace":{"workspace_id":"w3"},"tab":{"tab_id":"w3:t1"},"root_pane":{"pane_id":"w3:p1"}}}"#;
        let pane = parse_herdr_pane(reply).unwrap();
        assert_eq!(pane, "w3:p1");

        let run = herdr_run_spec(Os::Mac, &pane, &work(), &session);
        assert_eq!(&run.args[..3], ["pane", "run", "w3:p1"]);
        // No `cd`: the workspace was created in the folder already.
        assert_eq!(
            run.args[3],
            r"export CLAUDE_CONFIG_DIR='/data/it'\''s mine/code' && export SWITCHBOARD_PROFILE='work' && claude"
        );
    }

    #[test]
    fn herdr_reply_without_a_pane_is_a_clear_error() {
        for bad in [
            "",
            "not json",
            r#"{"result":{}}"#,
            r#"{"error":{"message":"no server"}}"#,
        ] {
            assert!(parse_herdr_pane(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn open_spec_for_herdr_tui_is_the_create_step() {
        let spec = open_spec(
            Os::Mac,
            app(TerminalApp::HerdrTui),
            &work(),
            &Session::default(),
            false,
        )
        .unwrap();
        assert_eq!(&spec.args[..2], ["workspace", "create"]);
    }

    #[test]
    fn herdr_app_empty_terminal_sets_the_profile_then_becomes_the_shell() {
        let cwd = PathBuf::from("/repos/my app");
        let session = Session {
            cwd: Some(&cwd),
            env: vec![],
            run: None,
        };
        let spec = herdr_app_spec(Os::Mac, &work(), &session, "hc", 42);
        assert_eq!(spec.program, "hc");
        assert_eq!(
            spec.args,
            [
                "run",
                "--bg",
                "--cwd",
                "/repos/my app",
                "--name",
                "work-42",
                "/bin/sh",
                "-c",
                r#"export CLAUDE_CONFIG_DIR='/data/it'\''s mine/code' && export SWITCHBOARD_PROFILE='work'; exec "${SHELL:-/bin/zsh}" -l"#,
            ]
        );
        // `hc run` has no --env option; passing one makes it the program.
        assert!(!spec.args.iter().any(|a| a == "--env" || a == "--"));
    }

    #[test]
    fn herdr_app_runs_claude_through_the_users_shell() {
        let session = Session {
            run: Some("claude".into()),
            ..Default::default()
        };
        let spec = herdr_app_spec(Os::Mac, &work(), &session, "hc", 1);
        assert!(spec
            .args
            .last()
            .unwrap()
            .ends_with("; exec \"${SHELL:-/bin/zsh}\" -lic 'exec claude'"));
    }

    #[test]
    fn herdr_app_default_profile_clears_the_config_dir() {
        let spec = herdr_app_spec(Os::Mac, &personal(), &Session::default(), "hc", 1);
        assert!(spec
            .args
            .last()
            .unwrap()
            .starts_with("unset CLAUDE_CONFIG_DIR && export SWITCHBOARD_PROFILE='me'; exec "));
    }

    #[test]
    fn herdr_app_name_fits_the_allowed_length() {
        let mut p = work();
        p.id = "a".repeat(32);
        let spec = herdr_app_spec(Os::Mac, &p, &Session::default(), "hc", 987_654_321);
        let name = &spec.args[spec.args.iter().position(|a| a == "--name").unwrap() + 1];
        assert!(name.len() <= 32, "{name}");
        assert!(name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'));
    }

    /// Runs the generated command line with a stand-in `hc` that executes
    /// what it is given, to prove the nested quoting survives two shells.
    #[cfg(unix)]
    #[test]
    fn herdr_app_command_survives_real_shells() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        // Stand-in hc: like the real one, the first word that is not one of
        // its options is the program. An unknown option would be run as a
        // program and fail, which is the bug this guards against.
        let hc = dir.path().join("hc");
        std::fs::write(
            &hc,
            "#!/bin/sh\nshift\nwhile [ $# -gt 0 ]; do case \"$1\" in --bg) shift;; --cwd|--name) shift 2;; *) break;; esac; done\nexec \"$@\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&hc, std::fs::Permissions::from_mode(0o755)).unwrap();
        let line = "printf '%s|%s' \"$CLAUDE_CONFIG_DIR\" \"it's $SWITCHBOARD_PROFILE\"";
        let session = Session {
            run: Some(line.into()),
            ..Default::default()
        };
        let spec = herdr_app_spec(Os::Mac, &work(), &session, &hc.to_string_lossy(), 1);
        let out = std::process::Command::new(&spec.program)
            .args(&spec.args)
            .env("SHELL", "/bin/sh")
            .env("HOME", dir.path())
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "/data/it's mine/code|it's work"
        );
    }

    #[test]
    fn built_in_terminal_is_always_offered() {
        for os in [Os::Mac, Os::Windows, Os::Linux] {
            assert_eq!(installed(os)[0], TerminalApp::Default);
        }
    }
}

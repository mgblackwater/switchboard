//! The command-line interface: the same actions as the window, for people
//! who live in a terminal.
//!
//! The CLI only reads the config. Profiles and projects are created in the
//! app, so the two never write the settings file at the same moment.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command as Process;

use crate::devcontainer::{self, PROFILE_ENV};
use crate::env::program_name;
use crate::error::{Error, Result};
use crate::model::{Config, Os, Profile};
use crate::terminal::{self, Session};
use crate::{desktop, quote, store, template};

pub const HELP: &str = "\
Switchboard: keep Claude accounts separate.

USAGE
  switchboard <command> [options]

PROFILES
  list                          Show profiles and projects
  desktop <profile>             Open Claude Desktop for a profile
  term <profile> [--claude] [--dir <path>]
                                Open a new terminal window for a profile
  run <profile> -- <command>    Run a command here, in this terminal, as a profile
                                  switchboard run work -- claude
  env <profile> [--powershell]  Print the lines that select a profile
                                  eval \"$(switchboard env work)\"

DEV CONTAINERS
  init <folder> [--no-firewall] [--allow-bypass] [--force]
                                Write a .devcontainer folder for Claude Code
  up <project> [--rebuild]      Start a project's container
  stop <project>                Stop a project's container
  shell <project> [--bash]      Open Claude Code (or bash) in the container, here

OTHER
  help, --help                  Show this text
  --version                     Show the version

A profile or project can be given by its id or its name.
Run with no command to open the app window.
";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Help,
    Version,
    List,
    Desktop {
        profile: String,
    },
    Term {
        profile: String,
        claude: bool,
        dir: Option<PathBuf>,
    },
    Run {
        profile: String,
        argv: Vec<String>,
    },
    Env {
        profile: String,
        powershell: bool,
    },
    Init {
        folder: PathBuf,
        firewall: bool,
        disable_bypass: bool,
        force: bool,
    },
    Up {
        project: String,
        rebuild: bool,
    },
    Stop {
        project: String,
    },
    Shell {
        project: String,
        bash: bool,
    },
}

/// Turns arguments (without the program name) into a command. The error is
/// a message for the user.
pub fn parse(args: &[String]) -> std::result::Result<Command, String> {
    let Some((name, rest)) = args.split_first() else {
        return Ok(Command::Help);
    };
    // `run` passes everything after `--` through untouched.
    let (rest, passthrough) = match rest.iter().position(|a| a == "--") {
        Some(i) if name == "run" => (&rest[..i], rest[i + 1..].to_vec()),
        _ => (rest, Vec::new()),
    };
    let mut flags: Vec<&str> = Vec::new();
    let mut values: Vec<(&str, &str)> = Vec::new();
    let mut positional: Vec<&str> = Vec::new();
    let mut iter = rest.iter().map(String::as_str);
    while let Some(arg) = iter.next() {
        if arg == "--dir" {
            let value = iter.next().ok_or("--dir needs a folder")?;
            values.push(("--dir", value));
        } else if arg.starts_with("--") {
            flags.push(arg);
        } else {
            positional.push(arg);
        }
    }
    let allowed = |ok: &[&str]| match flags.iter().find(|f| !ok.contains(f)) {
        Some(bad) => Err(format!(
            "Unknown option {bad} for '{name}'. Try: switchboard help"
        )),
        None => Ok(()),
    };
    let one = |what: &str| match positional.as_slice() {
        [single] => Ok(single.to_string()),
        [] => Err(format!("'{name}' needs a {what}. Try: switchboard help")),
        _ => Err(format!(
            "'{name}' takes one {what}, got {}",
            positional.len()
        )),
    };
    let has = |flag: &str| flags.contains(&flag);

    match name.as_str() {
        "help" | "--help" | "-h" => Ok(Command::Help),
        "version" | "--version" | "-V" => Ok(Command::Version),
        "list" | "ls" => {
            allowed(&[])?;
            Ok(Command::List)
        }
        "desktop" => {
            allowed(&[])?;
            Ok(Command::Desktop {
                profile: one("profile")?,
            })
        }
        "term" => {
            allowed(&["--claude"])?;
            let dir = values
                .iter()
                .find(|(k, _)| *k == "--dir")
                .map(|(_, v)| PathBuf::from(v));
            Ok(Command::Term {
                profile: one("profile")?,
                claude: has("--claude"),
                dir,
            })
        }
        "run" => {
            allowed(&[])?;
            if passthrough.is_empty() {
                return Err(
                    "'run' needs a command after --, for example: switchboard run work -- claude"
                        .into(),
                );
            }
            Ok(Command::Run {
                profile: one("profile")?,
                argv: passthrough,
            })
        }
        "env" => {
            allowed(&["--powershell"])?;
            Ok(Command::Env {
                profile: one("profile")?,
                powershell: has("--powershell"),
            })
        }
        "init" => {
            allowed(&["--no-firewall", "--allow-bypass", "--force"])?;
            Ok(Command::Init {
                folder: PathBuf::from(one("folder")?),
                firewall: !has("--no-firewall"),
                disable_bypass: !has("--allow-bypass"),
                force: has("--force"),
            })
        }
        "up" => {
            allowed(&["--rebuild"])?;
            Ok(Command::Up {
                project: one("project")?,
                rebuild: has("--rebuild"),
            })
        }
        "stop" => {
            allowed(&[])?;
            Ok(Command::Stop {
                project: one("project")?,
            })
        }
        "shell" => {
            allowed(&["--bash"])?;
            Ok(Command::Shell {
                project: one("project")?,
                bash: has("--bash"),
            })
        }
        other => Err(format!("Unknown command '{other}'. Try: switchboard help")),
    }
}

/// The lines that select `profile` in the current shell.
pub fn env_lines(profile: &Profile, powershell: bool) -> String {
    let mut lines = Vec::new();
    if powershell {
        match &profile.code_config_dir {
            Some(dir) => lines.push(format!(
                "$env:CLAUDE_CONFIG_DIR = {}",
                quote::powershell(&dir.to_string_lossy())
            )),
            None => {
                lines.push("Remove-Item Env:CLAUDE_CONFIG_DIR -ErrorAction SilentlyContinue".into())
            }
        }
        lines.push(format!(
            "$env:{PROFILE_ENV} = {}",
            quote::powershell(&profile.id)
        ));
    } else {
        match &profile.code_config_dir {
            Some(dir) => lines.push(format!(
                "export CLAUDE_CONFIG_DIR={}",
                quote::sh(&dir.to_string_lossy())
            )),
            None => lines.push("unset CLAUDE_CONFIG_DIR".into()),
        }
        lines.push(format!("export {PROFILE_ENV}={}", quote::sh(&profile.id)));
    }
    lines.join("\n") + "\n"
}

/// Applies a profile's environment to a child process.
fn apply_profile(process: &mut Process, profile: &Profile) {
    match &profile.code_config_dir {
        Some(dir) => process.env("CLAUDE_CONFIG_DIR", dir),
        None => process.env_remove("CLAUDE_CONFIG_DIR"),
    };
    process.env(PROFILE_ENV, &profile.id);
}

/// Runs a child in this terminal and returns its exit code.
fn run_here(mut process: Process, name: &str) -> Result<i32> {
    let status = process.status().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Error::MissingTool {
                tool: name.to_string(),
                hint: "Check that it is installed and on your PATH.".into(),
            }
        } else {
            Error::Io(e)
        }
    })?;
    Ok(status.code().unwrap_or(1))
}

fn list(os: Os, config: &Config, out: &mut dyn Write) -> Result<()> {
    if config.profiles.is_empty() {
        writeln!(out, "No profiles yet. Open the Switchboard app to add one.")?;
        return Ok(());
    }
    writeln!(out, "PROFILES")?;
    let width = config
        .profiles
        .iter()
        .map(|p| p.id.len())
        .max()
        .unwrap_or(0);
    for p in &config.profiles {
        let kind = if p.code_config_dir.is_some() || p.desktop_data_dir.is_some() {
            "separate logins"
        } else {
            "this computer's logins"
        };
        writeln!(out, "  {:<width$}  {}  ({kind})", p.id, p.name)?;
    }
    if !config.projects.is_empty() {
        // Without Docker the list is still useful, so a failure is not fatal.
        let containers = devcontainer::list().ok();
        writeln!(out, "\nPROJECTS")?;
        let width = config
            .projects
            .iter()
            .map(|p| p.id.len())
            .max()
            .unwrap_or(0);
        for p in &config.projects {
            let status = match &containers {
                Some(list) => match devcontainer::status(os, p, list) {
                    devcontainer::Status::Running => "running",
                    devcontainer::Status::Stopped => "stopped",
                    devcontainer::Status::NotCreated => "not started",
                    devcontainer::Status::NoConfig => "no dev container files",
                    devcontainer::Status::Unknown => "unknown",
                },
                None => "docker not reachable",
            };
            writeln!(
                out,
                "  {:<width$}  {}  [{status}]  {}",
                p.id,
                p.profile_id,
                p.path.display()
            )?;
        }
    }
    Ok(())
}

/// Carries out `command`. Returns the process exit code.
pub fn execute(
    command: Command,
    os: Os,
    root: &Path,
    version: &str,
    out: &mut dyn Write,
) -> Result<i32> {
    match command {
        Command::Help => {
            write!(out, "{HELP}")?;
            return Ok(0);
        }
        Command::Version => {
            writeln!(out, "switchboard {version}")?;
            return Ok(0);
        }
        Command::Init {
            folder,
            firewall,
            disable_bypass,
            force,
        } => {
            let folder = if folder.is_absolute() {
                folder
            } else {
                std::env::current_dir()?.join(folder)
            };
            let options = template::Options {
                firewall,
                disable_bypass,
                extra_domains: Vec::new(),
            };
            for file in template::scaffold(&folder, &options, force)? {
                writeln!(out, "wrote {}", file.display())?;
            }
            return Ok(0);
        }
        _ => {}
    }

    let config = store::load(root)?;
    match command {
        Command::List => list(os, &config, out)?,
        Command::Desktop { profile } => {
            let profile = config.find_profile(&profile)?;
            desktop::launch(os, &config, profile)?;
            writeln!(out, "Opening Claude Desktop for {}.", profile.name)?;
        }
        Command::Term {
            profile,
            claude,
            dir,
        } => {
            let profile = config.find_profile(&profile)?;
            let cwd = match dir {
                Some(dir) if dir.is_absolute() => dir,
                Some(dir) => std::env::current_dir()?.join(dir),
                None => std::env::current_dir()?,
            };
            let session = Session {
                cwd: Some(&cwd),
                env: Vec::new(),
                run: claude.then(|| "claude".to_string()),
            };
            terminal::open(os, config.terminal_choice(), profile, &session)?;
        }
        Command::Run { profile, argv } => {
            let profile = config.find_profile(&profile)?;
            if let Some(dir) = &profile.code_config_dir {
                std::fs::create_dir_all(dir)?;
            }
            let mut process = Process::new(program_name(&argv[0], os));
            process.args(&argv[1..]);
            apply_profile(&mut process, profile);
            return run_here(process, &argv[0]);
        }
        Command::Env {
            profile,
            powershell,
        } => {
            write!(
                out,
                "{}",
                env_lines(config.find_profile(&profile)?, powershell)
            )?;
        }
        Command::Up { project, rebuild } => {
            let project = config.find_project(&project)?;
            let profile = config.profile(&project.profile_id)?;
            writeln!(
                out,
                "Starting {} as {}. The first build can take several minutes.",
                project.name, profile.name
            )?;
            out.flush()?;
            // Show the build output live instead of capturing it.
            let spec = devcontainer::up_spec(os, project, profile, rebuild);
            let mut process = Process::new(&spec.program);
            process
                .args(&spec.args)
                .envs(spec.env.iter().map(|(k, v)| (k, v)));
            let code = run_here(process, "devcontainer")?;
            if code != 0 {
                return Ok(code);
            }
        }
        Command::Stop { project } => {
            let project = config.find_project(&project)?;
            devcontainer::stop(os, project)?;
            writeln!(out, "Stopped {}.", project.name)?;
        }
        Command::Shell { project, bash } => {
            let project = config.find_project(&project)?;
            let profile = config.profile(&project.profile_id)?;
            let mut process = Process::new(program_name("devcontainer", os));
            process
                .args(["exec", "--workspace-folder"])
                .arg(&project.path)
                .arg(if bash { "bash" } else { "claude" })
                .env(PROFILE_ENV, &profile.id);
            return run_here(process, "devcontainer");
        }
        Command::Help | Command::Version | Command::Init { .. } => unreachable!("handled above"),
    }
    Ok(0)
}

/// Parses and runs, printing any error. This is the whole CLI entry point.
pub fn main(
    args: &[String],
    os: Os,
    root: &Path,
    version: &str,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let command = match parse(args) {
        Ok(command) => command,
        Err(message) => {
            let _ = writeln!(err, "{message}");
            return 2;
        }
    };
    match execute(command, os, root, version, out) {
        Ok(code) => code,
        Err(error) => {
            let _ = writeln!(err, "Error: {error}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Project;

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(String::from).collect()
    }

    fn seeded() -> (tempfile::TempDir, Config) {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config
            .upsert_profile(Profile::system_default("personal", "Personal", "#112233"))
            .unwrap();
        config
            .upsert_profile(Profile::isolated(
                "work",
                "Work Acme",
                "#445566",
                dir.path(),
            ))
            .unwrap();
        config
            .upsert_project(Project {
                id: "api".into(),
                name: "API".into(),
                path: dir.path().join("api"),
                profile_id: "work".into(),
            })
            .unwrap();
        store::save(dir.path(), &config).unwrap();
        (dir, config)
    }

    fn run(dir: &Path, line: &str) -> (i32, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = main(&args(line), Os::Mac, dir, "9.9.9", &mut out, &mut err);
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    #[test]
    fn parses_every_command() {
        assert_eq!(parse(&[]).unwrap(), Command::Help);
        assert_eq!(parse(&args("--version")).unwrap(), Command::Version);
        assert_eq!(parse(&args("list")).unwrap(), Command::List);
        assert_eq!(
            parse(&args("desktop work")).unwrap(),
            Command::Desktop {
                profile: "work".into()
            }
        );
        assert_eq!(
            parse(&args("term work --claude --dir /repo")).unwrap(),
            Command::Term {
                profile: "work".into(),
                claude: true,
                dir: Some("/repo".into())
            }
        );
        assert_eq!(
            parse(&args("run work -- claude --resume --dir x")).unwrap(),
            Command::Run {
                profile: "work".into(),
                argv: args("claude --resume --dir x")
            }
        );
        assert_eq!(
            parse(&args("env work --powershell")).unwrap(),
            Command::Env {
                profile: "work".into(),
                powershell: true
            }
        );
        assert_eq!(
            parse(&args("init . --no-firewall --force")).unwrap(),
            Command::Init {
                folder: ".".into(),
                firewall: false,
                disable_bypass: true,
                force: true
            }
        );
        assert_eq!(
            parse(&args("up api --rebuild")).unwrap(),
            Command::Up {
                project: "api".into(),
                rebuild: true
            }
        );
        assert_eq!(
            parse(&args("stop api")).unwrap(),
            Command::Stop {
                project: "api".into()
            }
        );
        assert_eq!(
            parse(&args("shell api --bash")).unwrap(),
            Command::Shell {
                project: "api".into(),
                bash: true
            }
        );
    }

    #[test]
    fn rejects_bad_input_with_a_hint() {
        for bad in [
            "frobnicate",
            "desktop",
            "desktop a b",
            "term work --nope",
            "run work",
            "term work --dir",
            "up",
        ] {
            let message = parse(&args(bad)).unwrap_err();
            assert!(!message.is_empty(), "{bad}");
        }
        assert!(parse(&args("frobnicate"))
            .unwrap_err()
            .contains("switchboard help"));
    }

    #[test]
    fn help_and_version_need_no_config() {
        let dir = tempfile::tempdir().unwrap();
        let (code, out, _) = run(dir.path(), "help");
        assert_eq!(code, 0);
        assert!(out.contains("USAGE"));
        assert_eq!(
            run(dir.path(), "--version"),
            (0, "switchboard 9.9.9\n".into(), String::new())
        );
    }

    #[test]
    fn list_shows_profiles_and_projects() {
        let (dir, _) = seeded();
        let (code, out, _) = run(dir.path(), "list");
        assert_eq!(code, 0);
        assert!(out.contains("personal  Personal  (this computer's logins)"));
        assert!(out.contains("work      Work Acme  (separate logins)"));
        assert!(out.contains("PROJECTS"));
        assert!(out.contains("api  work"));
    }

    #[test]
    fn list_with_nothing_set_up_says_what_to_do() {
        let dir = tempfile::tempdir().unwrap();
        let (code, out, _) = run(dir.path(), "list");
        assert_eq!(code, 0);
        assert!(out.contains("No profiles yet"));
    }

    #[test]
    fn env_prints_shell_lines_and_matches_by_name() {
        let (dir, config) = seeded();
        let (code, out, _) = run(dir.path(), "env WORK");
        assert_eq!(code, 0);
        let expected = config
            .profile("work")
            .unwrap()
            .code_config_dir
            .clone()
            .unwrap();
        assert_eq!(
            out,
            format!(
                "export CLAUDE_CONFIG_DIR='{}'\nexport SWITCHBOARD_PROFILE='work'\n",
                expected.display()
            )
        );
        let (_, out, _) = run(dir.path(), "env personal --powershell");
        assert!(out.starts_with("Remove-Item Env:CLAUDE_CONFIG_DIR"));
        assert!(out.contains("$env:SWITCHBOARD_PROFILE = 'personal'"));
    }

    #[test]
    fn env_output_can_be_evaluated_by_a_shell() {
        let mut profile = Profile::system_default("work", "Work", "#112233");
        profile.code_config_dir = Some(PathBuf::from("/tmp/a b/it's/$HOME"));
        let script = format!(
            "{}printf '%s' \"$CLAUDE_CONFIG_DIR\"",
            env_lines(&profile, false)
        );
        let out = Process::new("sh").args(["-c", &script]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "/tmp/a b/it's/$HOME");
    }

    #[test]
    fn unknown_profile_is_a_clear_error() {
        let (dir, _) = seeded();
        let (code, _, err) = run(dir.path(), "env ghost");
        assert_eq!(code, 1);
        assert!(err.contains("profile 'ghost'"));
    }

    #[cfg(unix)]
    #[test]
    fn run_passes_profile_env_and_exit_code_to_the_child() {
        let (dir, config) = seeded();
        let marker = dir.path().join("seen.txt");
        let script = format!(
            "printf '%s|%s' \"$CLAUDE_CONFIG_DIR\" \"$SWITCHBOARD_PROFILE\" > '{}'; exit 7",
            marker.display()
        );
        let argv = vec![
            "run".to_string(),
            "work".into(),
            "--".into(),
            "sh".into(),
            "-c".into(),
            script,
        ];
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = main(&argv, Os::Mac, dir.path(), "0", &mut out, &mut err);
        assert_eq!(code, 7);
        let expected = config
            .profile("work")
            .unwrap()
            .code_config_dir
            .clone()
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(marker).unwrap(),
            format!("{}|work", expected.display())
        );
    }

    #[cfg(unix)]
    #[test]
    fn run_for_the_default_profile_clears_an_inherited_config_dir() {
        let (dir, _) = seeded();
        let marker = dir.path().join("seen.txt");
        let script = format!(
            "printf '%s' \"${{CLAUDE_CONFIG_DIR-unset}}\" > '{}'",
            marker.display()
        );
        let profile = Profile::system_default("personal", "Personal", "#112233");
        let mut process = Process::new("sh");
        process
            .args(["-c", &script])
            .env("CLAUDE_CONFIG_DIR", "/leaked/from/parent");
        apply_profile(&mut process, &profile);
        assert_eq!(run_here(process, "sh").unwrap(), 0);
        assert_eq!(std::fs::read_to_string(marker).unwrap(), "unset");
    }

    #[test]
    fn run_with_a_missing_program_reports_it() {
        let (dir, _) = seeded();
        let (code, _, err) = run(dir.path(), "run work -- definitely-not-a-real-program-xyz");
        assert_eq!(code, 1);
        assert!(err.contains("definitely-not-a-real-program-xyz"));
    }

    #[test]
    fn init_writes_the_template() {
        let repo = tempfile::tempdir().unwrap();
        let line = format!("init {} --no-firewall", repo.path().display());
        let (code, out, _) = run(repo.path(), &line);
        assert_eq!(code, 0);
        assert!(out.contains("devcontainer.json"));
        assert!(!repo.path().join(".devcontainer/init-firewall.sh").exists());
        let (code, _, err) = run(repo.path(), &line);
        assert_eq!(code, 1);
        assert!(err.contains("already exists"));
    }
}

//! Dev containers bound to a profile.
//!
//! Switchboard drives the standard `devcontainer` CLI and `docker`. The link
//! to a profile is one environment variable, `SWITCHBOARD_PROFILE`, which the
//! generated devcontainer.json puts into the name of the volume that holds
//! the Claude Code login. Two profiles therefore never share a credentials
//! volume, even for the same repository.

use std::path::Path;

use serde::Serialize;

use crate::command::CommandSpec;
use crate::desktop::same_path;
use crate::env::program_name;
use crate::error::{Error, Result};
use crate::model::{Os, Profile, Project, TerminalChoice};
use crate::quote;
use crate::terminal::{self, Session};

pub const PROFILE_ENV: &str = "SWITCHBOARD_PROFILE";
/// Label the devcontainer CLI puts on every container it creates.
const FOLDER_LABEL: &str = "devcontainer.local_folder";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    Running,
    Stopped,
    /// No container exists yet for this folder.
    NotCreated,
    /// The folder has no devcontainer.json.
    NoConfig,
    /// Docker could not be reached.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container {
    pub id: String,
    pub state: String,
    pub local_folder: String,
}

pub fn has_config(path: &Path) -> bool {
    path.join(".devcontainer")
        .join("devcontainer.json")
        .is_file()
        || path.join(".devcontainer.json").is_file()
}

/// `devcontainer up` for the project. `rebuild` replaces an existing
/// container, which is required after the project moves to another profile
/// because mounts are fixed when a container is created.
pub fn up_spec(os: Os, project: &Project, profile: &Profile, rebuild: bool) -> CommandSpec {
    let mut spec = CommandSpec::new(program_name("devcontainer", os))
        .args(["up", "--workspace-folder"])
        .arg(project.path.to_string_lossy())
        .env(PROFILE_ENV, &profile.id);
    if rebuild {
        spec = spec.arg("--remove-existing-container");
    }
    spec
}

/// Lists every dev container with its state and source folder.
pub fn list_spec() -> CommandSpec {
    CommandSpec::new("docker").args([
        "ps".to_string(),
        "-a".to_string(),
        "--filter".to_string(),
        format!("label={FOLDER_LABEL}"),
        "--format".to_string(),
        format!("{{{{.ID}}}}\t{{{{.State}}}}\t{{{{.Label \"{FOLDER_LABEL}\"}}}}"),
    ])
}

pub fn parse_list(output: &str) -> Vec<Container> {
    output
        .lines()
        .filter_map(|line| {
            let mut cols = line.trim_end_matches('\r').splitn(3, '\t');
            let id = cols.next()?.trim();
            let state = cols.next()?.trim();
            let folder = cols.next()?.trim();
            (!id.is_empty() && !folder.is_empty()).then(|| Container {
                id: id.to_string(),
                state: state.to_string(),
                local_folder: folder.to_string(),
            })
        })
        .collect()
}

/// The container for `project`, preferring a running one if several exist.
pub fn find<'a>(os: Os, project: &Project, containers: &'a [Container]) -> Option<&'a Container> {
    let folder = project.path.to_string_lossy();
    let mut matches = containers
        .iter()
        .filter(|c| same_path(os, &c.local_folder, &folder));
    let first = matches.next()?;
    if first.state == "running" {
        return Some(first);
    }
    Some(matches.find(|c| c.state == "running").unwrap_or(first))
}

pub fn status(os: Os, project: &Project, containers: &[Container]) -> Status {
    match find(os, project, containers) {
        Some(c) if c.state == "running" => Status::Running,
        Some(_) => Status::Stopped,
        None if has_config(&project.path) => Status::NotCreated,
        None => Status::NoConfig,
    }
}

pub fn list() -> Result<Vec<Container>> {
    Ok(parse_list(&list_spec().run()?))
}

/// Picks the useful part out of a failed `devcontainer up`.
///
/// The tool prints a long JavaScript stack trace last, which hides the
/// actual cause. On failure it also prints one JSON line to stdout with a
/// `message` and `description`; that, plus the last real log lines, is what
/// a person needs to see.
pub fn summarize_failure(stdout: &str, stderr: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let json = stdout
        .lines()
        .rev()
        .find_map(|l| serde_json::from_str::<serde_json::Value>(l.trim()).ok());
    if let Some(json) = json {
        for key in ["message", "description"] {
            if let Some(text) = json[key].as_str().map(str::trim).filter(|t| !t.is_empty()) {
                if !parts.iter().any(|p| p == text) {
                    parts.push(text.to_string());
                }
            }
        }
    }
    let is_noise = |line: &str| {
        let t = line.trim_start();
        t.is_empty()
            || t.starts_with("at ")
            || t.starts_with("{\"outcome\"")
            || t.starts_with("node:internal")
    };
    let lines: Vec<&str> = stderr.lines().filter(|l| !is_noise(l)).collect();
    let tail: Vec<&str> = lines.iter().rev().take(15).rev().copied().collect();
    if !tail.is_empty() {
        parts.push(tail.join("\n"));
    }
    if parts.is_empty() {
        parts.push("The devcontainer tool stopped without saying why.".into());
    }
    parts.join("\n\n")
}

/// Makes one line of tool output fit for showing to a person: drops the
/// `[2026-...Z]` time stamp and terminal colour codes. Returns `None` for
/// lines with nothing left.
pub fn clean_line(line: &str) -> Option<String> {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // An escape sequence: ESC [ ... letter.
            if chars.peek() == Some(&'[') {
                chars.next();
                for d in chars.by_ref() {
                    if d.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        } else if !c.is_control() || c == '\t' {
            out.push(c);
        }
    }
    let mut text = out.trim();
    if text.starts_with('[') {
        if let Some(end) = text.find("] ") {
            let stamp = &text[1..end];
            if stamp.len() >= 20 && stamp.ends_with('Z') && stamp.contains('T') {
                text = text[end + 2..].trim();
            }
        } else if text.ends_with("Z]") {
            text = "";
        }
    }
    (!text.is_empty()).then(|| text.to_string())
}

/// A running `devcontainer up`, which the caller may stop early.
pub type SharedChild = std::sync::Arc<std::sync::Mutex<std::process::Child>>;

/// Starts the container, reporting progress as it goes.
///
/// `on_start` receives the running process so it can be cancelled.
/// `on_line` is called with each cleaned line of output. When `log` is
/// given, the tool's complete output is saved there, so a failure can be
/// read in full.
pub fn up_streaming(
    os: Os,
    project: &Project,
    profile: &Profile,
    rebuild: bool,
    log: Option<&Path>,
    on_start: &mut dyn FnMut(SharedChild),
    on_line: &mut dyn FnMut(&str),
) -> Result<()> {
    use std::io::{BufRead, BufReader, Read};

    if !has_config(&project.path) {
        return Err(Error::Invalid(format!(
            "{} has no .devcontainer/devcontainer.json. Generate one first.",
            project.path.display()
        )));
    }
    let spec = up_spec(os, project, profile, rebuild);
    let mut child = spec.spawn_piped().map_err(|e| match e {
        Error::MissingTool { tool, .. } => Error::MissingTool {
            tool,
            hint: "Install it with: npm install -g @devcontainers/cli".into(),
        },
        other => other,
    })?;
    let stderr_pipe = child.stderr.take();
    let stdout_pipe = child.stdout.take();
    let child: SharedChild = std::sync::Arc::new(std::sync::Mutex::new(child));
    on_start(child.clone());

    // stdout carries the final JSON result; read it on the side so a full
    // pipe can never stall the tool.
    let stdout_reader = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(mut pipe) = stdout_pipe {
            let _ = pipe.read_to_string(&mut text);
        }
        text
    });

    let mut stderr = String::new();
    if let Some(pipe) = stderr_pipe {
        let mut reader = BufReader::new(pipe);
        let mut raw = Vec::new();
        // Read bytes, not strings: build output is not always valid UTF-8.
        while reader
            .read_until(b'\n', &mut raw)
            .map(|n| n > 0)
            .unwrap_or(false)
        {
            let line = String::from_utf8_lossy(&raw).into_owned();
            // Progress bars redraw with carriage returns; show the last state.
            for piece in line.split('\r') {
                if let Some(clean) = clean_line(piece) {
                    on_line(&clean);
                }
            }
            stderr.push_str(&line);
            raw.clear();
        }
    }
    let stdout = stdout_reader.join().unwrap_or_default();
    let ok = child
        .lock()
        .map(|mut c| c.wait().map(|s| s.success()).unwrap_or(false))
        .unwrap_or(false);

    let mut saved = None;
    if let Some(log) = log {
        if let Some(dir) = log.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let text = format!(
            "$ {}\n\n--- output ---\n{stderr}\n--- result ---\n{stdout}\n",
            spec.display()
        );
        if std::fs::write(log, text).is_ok() {
            saved = Some(log);
        }
    }
    if ok {
        return Ok(());
    }
    let mut detail = summarize_failure(&stdout, &stderr);
    if let Some(log) = saved {
        detail.push_str(&format!("\n\nFull log: {}", log.display()));
    }
    Err(Error::Invalid(format!(
        "The container for {} did not start.\n\n{detail}",
        project.name
    )))
}

/// Starts the container and waits, without progress reports.
pub fn up(
    os: Os,
    project: &Project,
    profile: &Profile,
    rebuild: bool,
    log: Option<&Path>,
) -> Result<()> {
    up_streaming(os, project, profile, rebuild, log, &mut |_| {}, &mut |_| {})
}

pub fn stop(os: Os, project: &Project) -> Result<()> {
    let containers = list()?;
    let container = find(os, project, &containers)
        .ok_or_else(|| Error::NotFound(format!("a container for {}", project.path.display())))?;
    CommandSpec::new("docker")
        .args(["stop", &container.id])
        .run()
        .map(|_| ())
}

/// The command typed into the terminal to enter the container.
pub fn exec_command_line(os: Os, project: &Project, command: &str) -> String {
    let folder = project.path.to_string_lossy();
    let quoted = match os {
        Os::Windows => quote::powershell(&folder),
        _ => quote::sh(&folder),
    };
    format!("devcontainer exec --workspace-folder {quoted} {command}")
}

/// Opens a terminal running `command` (for example `claude` or `bash`)
/// inside the project's container.
pub fn open_shell(
    os: Os,
    choice: TerminalChoice,
    project: &Project,
    profile: &Profile,
    command: &str,
) -> Result<()> {
    let session = Session {
        cwd: Some(&project.path),
        env: Vec::new(),
        run: Some(exec_command_line(os, project, command)),
    };
    terminal::open(os, choice, profile, &session)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tests that change PATH must not run at the same time.
    static PATH_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    use std::path::PathBuf;

    fn project(path: &str) -> Project {
        Project {
            id: "api".into(),
            name: "API".into(),
            path: PathBuf::from(path),
            profile_id: "work".into(),
        }
    }

    fn profile() -> Profile {
        Profile::isolated("work", "Work", "#112233", Path::new("/sb"))
    }

    #[test]
    fn up_passes_profile_through_environment() {
        let spec = up_spec(Os::Mac, &project("/repos/my api"), &profile(), false);
        assert_eq!(spec.program, "devcontainer");
        assert_eq!(spec.args, ["up", "--workspace-folder", "/repos/my api"]);
        assert_eq!(spec.env, [(PROFILE_ENV.to_string(), "work".to_string())]);
        let rebuild = up_spec(Os::Mac, &project("/repos/my api"), &profile(), true);
        assert_eq!(rebuild.args.last().unwrap(), "--remove-existing-container");
    }

    #[test]
    fn list_format_is_a_valid_go_template() {
        let spec = list_spec();
        assert_eq!(
            spec.args.last().unwrap(),
            "{{.ID}}\t{{.State}}\t{{.Label \"devcontainer.local_folder\"}}"
        );
    }

    #[test]
    fn parses_docker_output_including_paths_with_spaces() {
        let out = "abc123\trunning\t/repos/my api\r\ndef456\texited\t/repos/other\n\nbroken line\n";
        let list = parse_list(out);
        assert_eq!(list.len(), 2);
        assert_eq!(
            list[0],
            Container {
                id: "abc123".into(),
                state: "running".into(),
                local_folder: "/repos/my api".into()
            }
        );
        assert_eq!(list[1].state, "exited");
    }

    #[test]
    fn status_reflects_container_state() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_string_lossy().into_owned();
        let p = project(&path);
        assert_eq!(status(Os::Mac, &p, &[]), Status::NoConfig);

        std::fs::create_dir(dir.path().join(".devcontainer")).unwrap();
        std::fs::write(dir.path().join(".devcontainer/devcontainer.json"), "{}").unwrap();
        assert_eq!(status(Os::Mac, &p, &[]), Status::NotCreated);

        let stopped = Container {
            id: "a".into(),
            state: "exited".into(),
            local_folder: path.clone(),
        };
        let running = Container {
            id: "b".into(),
            state: "running".into(),
            local_folder: format!("{path}/"),
        };
        assert_eq!(
            status(Os::Mac, &p, std::slice::from_ref(&stopped)),
            Status::Stopped
        );
        let both = [stopped, running];
        assert_eq!(status(Os::Mac, &p, &both), Status::Running);
        assert_eq!(find(Os::Mac, &p, &both).unwrap().id, "b");
    }

    #[test]
    fn windows_folder_match_ignores_case_and_slash_direction() {
        let p = project(r"C:\Repos\Api");
        let c = Container {
            id: "a".into(),
            state: "running".into(),
            local_folder: "c:/repos/api".into(),
        };
        assert_eq!(find(Os::Windows, &p, &[c]).unwrap().id, "a");
    }

    #[test]
    fn exec_line_quotes_the_folder_per_shell() {
        assert_eq!(
            exec_command_line(Os::Mac, &project("/repos/it's"), "claude"),
            r"devcontainer exec --workspace-folder '/repos/it'\''s' claude"
        );
        assert_eq!(
            exec_command_line(Os::Windows, &project(r"C:\repos\o'b"), "bash"),
            r"devcontainer exec --workspace-folder 'C:\repos\o''b' bash"
        );
    }

    #[test]
    fn failure_summary_shows_the_cause_not_the_stack_trace() {
        let stdout = r#"{"outcome":"error","message":"Command failed: docker buildx build","description":"An error occurred building the image."}"#;
        let stderr = "[1 ms] @devcontainers/cli 0.91.0\n#8 ERROR: process \"/bin/sh -c apt-get update\" did not complete successfully: exit code: 100\nError: Command failed: docker buildx build\n    at Lp (/opt/x/devContainersSpecCLI.js:473:1910)\n    at async OL (/opt/x/devContainersSpecCLI.js:473:608)\n";
        let summary = summarize_failure(stdout, stderr);
        assert!(summary.starts_with(
            "Command failed: docker buildx build\n\nAn error occurred building the image."
        ));
        assert!(summary.contains("did not complete successfully: exit code: 100"));
        assert!(!summary.contains("devContainersSpecCLI.js"));
    }

    #[test]
    fn failure_summary_copes_with_no_output() {
        assert!(summarize_failure("", "").contains("without saying why"));
        assert!(
            summarize_failure("not json", "    at x (y.js:1:1)\n").contains("without saying why")
        );
    }

    #[test]
    fn clean_line_strips_time_stamps_and_colours() {
        assert_eq!(
            clean_line("[2026-11-30T10:37:20.807Z] Setting up nodejs ...").as_deref(),
            Some("Setting up nodejs ...")
        );
        assert_eq!(
            clean_line("\u{1b}[1m\u{1b}[32m#8 DONE 3.2s\u{1b}[0m").as_deref(),
            Some("#8 DONE 3.2s")
        );
        assert_eq!(clean_line("[2026-11-30T10:37:20.884Z] "), None);
        assert_eq!(clean_line("   "), None);
        // Square brackets that are not a time stamp are kept.
        assert_eq!(
            clean_line("[1/5] FROM ubuntu").as_deref(),
            Some("[1/5] FROM ubuntu")
        );
    }

    /// Runs a stand-in `devcontainer` to prove lines arrive one by one and
    /// that a failure is summarised and logged.
    #[cfg(unix)]
    #[test]
    fn streaming_reports_lines_and_failure() {
        use std::os::unix::fs::PermissionsExt;
        let _guard = PATH_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(repo.join(".devcontainer")).unwrap();
        std::fs::write(repo.join(".devcontainer/devcontainer.json"), "{}").unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let tool = bin.join("devcontainer");
        std::fs::write(
            &tool,
            "#!/bin/sh\necho '[2026-11-30T10:00:00.000Z] step one' >&2\necho \"profile=$SWITCHBOARD_PROFILE\" >&2\nif [ \"$FAIL\" = 1 ]; then echo '{\"outcome\":\"error\",\"message\":\"boom\"}'; exit 1; fi\necho '{\"outcome\":\"success\"}'\n",
        )
        .unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let old_path = std::env::var("PATH").unwrap_or_default();
        std::env::set_var("PATH", format!("{}:{old_path}", bin.display()));

        let p = project(&repo.to_string_lossy());
        let log = dir.path().join("logs/run.log");
        let mut lines = Vec::new();
        let mut started = 0;
        let result = up_streaming(
            Os::Mac,
            &p,
            &profile(),
            false,
            Some(&log),
            &mut |_| started += 1,
            &mut |l| lines.push(l.to_string()),
        );
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(started, 1);
        assert_eq!(lines, ["step one", "profile=work"]);
        assert!(std::fs::read_to_string(&log).unwrap().contains("step one"));

        std::env::set_var("FAIL", "1");
        let err = up(Os::Mac, &p, &profile(), false, Some(&log))
            .unwrap_err()
            .to_string();
        std::env::remove_var("FAIL");
        std::env::set_var("PATH", old_path);
        assert!(err.contains("boom"), "{err}");
        assert!(err.contains("Full log:"), "{err}");
    }
}

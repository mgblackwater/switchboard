//! Finding tools on PATH, and repairing PATH for GUI launches on macOS.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::model::Os;

/// Looks `name` up on PATH. On Windows it also tries the usual executable
/// extensions, because tools installed through npm are `.cmd` shims.
pub fn find_in_path(name: &str, os: Os) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    find_in(name, os, std::env::split_paths(&path))
}

fn find_in(name: &str, os: Os, dirs: impl Iterator<Item = PathBuf>) -> Option<PathBuf> {
    let candidates: Vec<String> = match os {
        // A file with no extension cannot be started on Windows, yet npm
        // writes one next to every `.cmd` shim (it is for Git Bash). Matching
        // it would hand `Command::new` a bare name, which only looks for
        // `.exe` and fails with "program not found". So the bare name counts
        // only when it already carries an extension, such as `claude.exe`.
        Os::Windows => {
            let given = Path::new(name)
                .extension()
                .is_some()
                .then(|| name.to_string());
            given
                .into_iter()
                .chain(
                    [".exe", ".cmd", ".bat"]
                        .iter()
                        .map(|ext| format!("{name}{ext}")),
                )
                .collect()
        }
        _ => vec![name.to_string()],
    };
    for dir in dirs {
        for candidate in &candidates {
            let full = dir.join(candidate);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    None
}

/// The name to hand to `Command::new`. Rust only appends `.exe` on Windows,
/// so an npm-installed `devcontainer.cmd` has to be named in full.
pub fn program_name(name: &str, os: Os) -> String {
    if os == Os::Windows {
        if let Some(found) = find_in_path(name, os) {
            if let Some(file) = found.file_name() {
                return file.to_string_lossy().into_owned();
            }
        }
    }
    name.to_string()
}

/// Apps started from Finder or the Dock get a bare PATH without Homebrew,
/// nvm or Docker's bin directory, so `docker` and `devcontainer` would look
/// missing. This rebuilds PATH from three sources, in order:
///
/// 1. `extra`: folders the user added by hand in the app.
/// 2. The PATH of the user's login shell.
/// 3. The current PATH, then the usual install folders that exist.
///
/// Does nothing on Windows, where GUI apps inherit the full PATH.
pub fn adopt_login_shell_path(os: Os, extra: &[PathBuf]) {
    if os == Os::Windows {
        return;
    }
    let mut parts: Vec<String> = extra
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    if let Some(shell_path) = login_shell_path() {
        parts.push(shell_path);
    }
    parts.push(std::env::var("PATH").unwrap_or_default());
    parts.extend(well_known_dirs(dirs::home_dir().as_deref()));
    std::env::set_var("PATH", merge_paths(&parts.join(":"), ""));
}

/// Folders where developer tools are commonly installed. Version managers
/// such as mise and asdf put small launchers ("shims") in one folder, which
/// is what lets a tool be found without running the shell's start-up files.
fn well_known_dirs(home: Option<&Path>) -> Vec<String> {
    let mut dirs: Vec<PathBuf> = vec!["/opt/homebrew/bin".into(), "/usr/local/bin".into()];
    if let Some(home) = home {
        for rel in [
            ".local/bin",
            ".cargo/bin",
            ".herdr/bin",
            ".herdr-core/bin",
            ".local/share/herdr-core/bin",
            ".local/share/herdr/bin",
            ".npm-global/bin",
            ".volta/bin",
            ".bun/bin",
            ".local/share/mise/shims",
            ".asdf/shims",
            ".local/share/fnm/aliases/default/bin",
            ".nvm/current/bin",
            "Library/pnpm",
            ".docker/bin",
            ".orbstack/bin",
            ".rd/bin",
        ] {
            dirs.push(home.join(rel));
        }
    }
    dirs.push("/Applications/Docker.app/Contents/Resources/bin".into());
    dirs.into_iter()
        .filter(|d| d.is_dir())
        .map(|d| d.to_string_lossy().into_owned())
        .collect()
}

const MARK: &str = "__SWITCHBOARD_PATH__";

/// The command given to the login shell. Tools such as mise, asdf and
/// direnv only fix PATH just before a prompt is drawn, which never happens
/// for a one-off command, so those "before prompt" hooks are run by hand.
fn path_probe_script(shell: &str) -> String {
    let print = format!("printf '%s%s%s' {MARK} \"$PATH\" {MARK}");
    let name = Path::new(shell)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match name.as_str() {
        "zsh" => format!(
            "{{ for f in $chpwd_functions $precmd_functions; do \"$f\"; done; }} >/dev/null 2>&1; {print}"
        ),
        "bash" => format!("{{ eval \"${{PROMPT_COMMAND:-}}\"; }} >/dev/null 2>&1; {print}"),
        _ => print,
    }
}

fn login_shell_path() -> Option<String> {
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|s| Path::new(s).is_absolute())?;
    run_path_probe(&shell)
}

fn run_path_probe(shell: &str) -> Option<String> {
    let mut child = Command::new(shell)
        .args(["-ilc", &path_probe_script(shell)])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // A misbehaving rc file must not hang app start-up.
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let out = child.wait_with_output().ok()?;
    extract_marked(&String::from_utf8_lossy(&out.stdout))
}

fn extract_marked(output: &str) -> Option<String> {
    let start = output.find(MARK)? + MARK.len();
    let end = output[start..].find(MARK)? + start;
    let value = output[start..end].trim();
    (!value.is_empty()).then(|| value.to_string())
}

/// `first` entries, then any from `second` not already present.
fn merge_paths(first: &str, second: &str) -> String {
    let mut seen: Vec<&str> = Vec::new();
    for entry in first.split(':').chain(second.split(':')) {
        if !entry.is_empty() && !seen.contains(&entry) {
            seen.push(entry);
        }
    }
    seen.join(":")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_path_between_markers_ignoring_rc_noise() {
        let out = format!("Welcome!\n{MARK}/a:/b{MARK}\nbye");
        assert_eq!(extract_marked(&out).as_deref(), Some("/a:/b"));
        assert_eq!(extract_marked("no markers"), None);
        assert_eq!(extract_marked(&format!("{MARK}{MARK}")), None);
    }

    #[test]
    fn well_known_dirs_lists_only_folders_that_exist() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join(".local/share/mise/shims")).unwrap();
        let dirs = well_known_dirs(Some(home.path()));
        let shims = home
            .path()
            .join(".local/share/mise/shims")
            .to_string_lossy()
            .into_owned();
        assert!(dirs.contains(&shims));
        assert!(!dirs.iter().any(|d| d.ends_with(".volta/bin")));
    }

    /// The case that broke for a real user: a version manager that only
    /// adds its folder to PATH from a "before prompt" hook.
    #[cfg(unix)]
    #[test]
    fn probe_sees_path_set_by_a_prompt_hook() {
        for (shell, rc, hook) in [
            ("/bin/zsh", ".zshrc", "late_path() { export PATH=\"/hooked/bin:$PATH\"; }\nprecmd_functions+=(late_path)\n"),
            ("/bin/bash", ".bashrc", "PROMPT_COMMAND='export PATH=\"/hooked/bin:$PATH\"'\n"),
        ] {
            let shell = if std::path::Path::new(shell).exists() { shell.to_string() } else { format!("/usr{shell}") };
            if !std::path::Path::new(&shell).exists() {
                eprintln!("skipping {shell}: not installed");
                continue;
            }
            let home = tempfile::tempdir().unwrap();
            std::fs::write(home.path().join(rc), hook).unwrap();
            let out = Command::new(&shell)
                .args(["-ic", &path_probe_script(&shell)])
                .env("HOME", home.path())
                .env("ZDOTDIR", home.path())
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
                .unwrap();
            let path = extract_marked(&String::from_utf8_lossy(&out.stdout)).unwrap_or_default();
            assert!(path.starts_with("/hooked/bin:"), "{shell}: {path}");
        }
    }

    #[test]
    fn merge_keeps_order_and_drops_duplicates() {
        assert_eq!(merge_paths("/a:/b", "/b:/c::"), "/a:/b:/c");
    }

    #[test]
    fn windows_lookup_tries_cmd_extension() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("devcontainer.cmd"), "").unwrap();
        let dirs = || std::iter::once(dir.path().to_path_buf());
        let found = find_in("devcontainer", Os::Windows, dirs()).unwrap();
        assert_eq!(found.file_name().unwrap(), "devcontainer.cmd");
        assert!(find_in("devcontainer", Os::Mac, dirs()).is_none());
    }

    /// npm writes `devcontainer` (for Git Bash), `devcontainer.cmd` and
    /// `devcontainer.ps1` side by side. Windows must pick the `.cmd`.
    #[test]
    fn windows_lookup_skips_npm_bash_shim() {
        let dir = tempfile::tempdir().unwrap();
        for file in ["devcontainer", "devcontainer.cmd", "devcontainer.ps1"] {
            std::fs::write(dir.path().join(file), "").unwrap();
        }
        let dirs = || std::iter::once(dir.path().to_path_buf());
        let found = find_in("devcontainer", Os::Windows, dirs()).unwrap();
        assert_eq!(found.file_name().unwrap(), "devcontainer.cmd");
        // Mac and Linux still use the file with no extension.
        let found = find_in("devcontainer", Os::Mac, dirs()).unwrap();
        assert_eq!(found.file_name().unwrap(), "devcontainer");
    }

    #[test]
    fn windows_lookup_accepts_a_name_with_its_extension() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("claude.exe"), "").unwrap();
        let dirs = || std::iter::once(dir.path().to_path_buf());
        let found = find_in("claude.exe", Os::Windows, dirs()).unwrap();
        assert_eq!(found.file_name().unwrap(), "claude.exe");
        assert_eq!(
            find_in("claude", Os::Windows, dirs())
                .unwrap()
                .file_name()
                .unwrap(),
            "claude.exe"
        );
    }
}

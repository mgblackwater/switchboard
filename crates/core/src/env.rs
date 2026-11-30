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
        Os::Windows => ["", ".exe", ".cmd", ".bat"]
            .iter()
            .map(|ext| format!("{name}{ext}"))
            .collect(),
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
/// missing. This asks the user's login shell for its PATH and adopts it.
/// Does nothing on Windows, where GUI apps inherit the full PATH.
pub fn adopt_login_shell_path(os: Os) {
    if os == Os::Windows {
        return;
    }
    let current = std::env::var("PATH").unwrap_or_default();
    let merged = match login_shell_path() {
        Some(shell_path) => merge_paths(&shell_path, &current),
        None => merge_paths(&current, "/opt/homebrew/bin:/usr/local/bin"),
    };
    std::env::set_var("PATH", merged);
}

const MARK: &str = "__SWITCHBOARD_PATH__";

fn login_shell_path() -> Option<String> {
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|s| Path::new(s).is_absolute())?;
    // Markers fence the value off from anything rc files print.
    let script = format!("printf '%s%s%s' {MARK} \"$PATH\" {MARK}");
    let mut child = Command::new(shell)
        .args(["-ilc", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // A misbehaving rc file must not hang app start-up.
    let deadline = Instant::now() + Duration::from_secs(5);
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
}

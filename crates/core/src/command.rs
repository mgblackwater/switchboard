//! A plain description of a process to run. Builders return `CommandSpec`
//! instead of spawning directly, so tests can assert on the exact program,
//! arguments and environment for each operating system.

use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};

use crate::error::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: Option<PathBuf>,
}

impl CommandSpec {
    pub fn new(program: impl Into<String>) -> Self {
        CommandSpec {
            program: program.into(),
            ..Default::default()
        }
    }

    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Human-readable form for error messages. Not a shell-safe string.
    pub fn display(&self) -> String {
        let mut s = self.program.clone();
        for a in &self.args {
            s.push(' ');
            s.push_str(a);
        }
        s
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.args);
        for (k, v) in &self.env {
            cmd.env(k, v);
        }
        if let Some(cwd) = &self.cwd {
            cmd.current_dir(cwd);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW: stop helper tools flashing a console window.
            cmd.creation_flags(0x0800_0000);
        }
        cmd
    }

    /// Starts the process and returns without waiting for it.
    pub fn spawn_detached(&self) -> Result<Child> {
        self.command()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| self.spawn_error(e))
    }

    /// Starts the process with stdout and stderr piped, for callers that
    /// want to read the output as it is produced.
    pub fn spawn_piped(&self) -> Result<Child> {
        self.command()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| self.spawn_error(e))
    }

    /// Runs to completion and returns (succeeded, stdout, stderr) without
    /// judging the result, for callers that need both streams.
    pub fn run_captured(&self) -> Result<(bool, String, String)> {
        let out: Output = self
            .command()
            .stdin(Stdio::null())
            .output()
            .map_err(|e| self.spawn_error(e))?;
        Ok((
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        ))
    }

    /// Runs to completion and returns stdout, or an error carrying stderr.
    pub fn run(&self) -> Result<String> {
        let out: Output = self
            .command()
            .stdin(Stdio::null())
            .output()
            .map_err(|e| self.spawn_error(e))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let stdout = String::from_utf8_lossy(&out.stdout);
            let detail = if stderr.trim().is_empty() {
                stdout
            } else {
                stderr
            };
            Err(Error::CommandFailed {
                command: self.display(),
                detail: tail(detail.trim(), 1200),
            })
        }
    }

    fn spawn_error(&self, e: std::io::Error) -> Error {
        if e.kind() == std::io::ErrorKind::NotFound {
            Error::MissingTool {
                tool: self.program.clone(),
                hint: "Check that it is installed and on your PATH.".into(),
            }
        } else {
            Error::CommandFailed {
                command: self.display(),
                detail: e.to_string(),
            }
        }
    }
}

/// Last `max` characters of `s`; build tools put the useful part at the end.
fn tail(s: &str, max: usize) -> String {
    let count = s.chars().count();
    if count <= max {
        s.to_string()
    } else {
        let skipped: String = s.chars().skip(count - max).collect();
        format!("...{skipped}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_keeps_the_end() {
        assert_eq!(tail("abc", 10), "abc");
        assert_eq!(tail("abcdef", 3), "...def");
    }

    #[test]
    fn missing_program_is_reported_as_missing_tool() {
        let err = CommandSpec::new("definitely-not-a-real-program-xyz")
            .run()
            .unwrap_err();
        assert!(matches!(err, Error::MissingTool { .. }), "{err}");
    }
}

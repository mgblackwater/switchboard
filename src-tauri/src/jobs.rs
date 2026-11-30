//! Long-running container work (start, rebuild, stop) done in the
//! background, so the window stays usable and can show progress.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use serde::Serialize;
use switchboard_core::devcontainer::{self, SharedChild};
use tauri::{AppHandle, Emitter};

use crate::commands::CmdResult;
use crate::state;

/// How many recent output lines are kept for the "show details" view.
const KEEP_LINES: usize = 200;

pub struct Job {
    pub action: &'static str,
    pub started: Instant,
    pub lines: VecDeque<String>,
    child: Option<SharedChild>,
    cancelled: bool,
}

#[derive(Default)]
pub struct Jobs {
    running: HashMap<String, Job>,
    /// The last failure per project, kept until the next attempt or until
    /// the user dismisses it.
    errors: HashMap<String, String>,
}

#[derive(Serialize)]
pub struct JobView {
    pub action: &'static str,
    pub seconds: u64,
    /// The most recent line of output.
    pub line: String,
    /// The last few lines, oldest first.
    pub tail: Vec<String>,
}

impl Jobs {
    pub fn view(&self, project_id: &str) -> Option<JobView> {
        self.running.get(project_id).map(|job| JobView {
            action: job.action,
            seconds: job.started.elapsed().as_secs(),
            line: job.lines.back().cloned().unwrap_or_default(),
            tail: job.lines.iter().rev().take(14).rev().cloned().collect(),
        })
    }

    pub fn error(&self, project_id: &str) -> Option<String> {
        self.errors.get(project_id).cloned()
    }
}

#[derive(Serialize, Clone)]
struct Progress<'a> {
    id: &'a str,
    line: &'a str,
}

#[derive(Serialize, Clone)]
struct Done<'a> {
    id: &'a str,
    ok: bool,
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Registers a job for the project, or refuses if one is already running.
fn begin(app: &AppHandle, id: &str, action: &'static str) -> CmdResult<()> {
    let st = state(app);
    let mut jobs = st.jobs.lock().expect("jobs lock");
    if jobs.running.contains_key(id) {
        return Err("This container is already busy. Wait for it to finish, or cancel it.".into());
    }
    jobs.errors.remove(id);
    jobs.running.insert(
        id.to_string(),
        Job {
            action,
            started: Instant::now(),
            lines: VecDeque::new(),
            child: None,
            cancelled: false,
        },
    );
    Ok(())
}

/// Removes the job, records a failure unless it was cancelled, and tells
/// the window and the tray.
fn finish(app: &AppHandle, id: &str, result: Result<(), String>) {
    let ok = result.is_ok();
    {
        let st = state(app);
        let mut jobs = st.jobs.lock().expect("jobs lock");
        let cancelled = jobs.running.remove(id).is_some_and(|job| job.cancelled);
        if let Err(message) = result {
            if !cancelled {
                jobs.errors.insert(id.to_string(), message);
            }
        }
    }
    let _ = app.emit("container-done", Done { id, ok });
    crate::commands::refresh_tray(app);
}

/// Starts (or rebuilds) a project's container in the background.
pub fn start_up(app: &AppHandle, id: &str, rebuild: bool) -> CmdResult<()> {
    let config = state(app).config.lock().expect("config lock").clone();
    let project = config.project(id).map_err(text)?.clone();
    let profile = config.profile(&project.profile_id).map_err(text)?.clone();
    begin(app, id, if rebuild { "Rebuilding" } else { "Starting" })?;

    let app = app.clone();
    let id = id.to_string();
    std::thread::spawn(move || {
        let os = state(&app).os;
        let log = state(&app)
            .root
            .join("logs")
            .join(format!("container-{}.log", project.id));
        let mut last_emit = Instant::now() - Duration::from_secs(1);
        let result = devcontainer::up_streaming(
            os,
            &project,
            &profile,
            rebuild,
            Some(&log),
            &mut |child| {
                let st = state(&app);
                let mut jobs = st.jobs.lock().expect("jobs lock");
                if let Some(job) = jobs.running.get_mut(&id) {
                    job.child = Some(child);
                }
            },
            &mut |line| {
                {
                    let st = state(&app);
                    let mut jobs = st.jobs.lock().expect("jobs lock");
                    if let Some(job) = jobs.running.get_mut(&id) {
                        if job.lines.len() == KEEP_LINES {
                            job.lines.pop_front();
                        }
                        job.lines.push_back(line.to_string());
                    }
                }
                // A build can print hundreds of lines a second; the window
                // only needs a few updates a second.
                if last_emit.elapsed() >= Duration::from_millis(150) {
                    last_emit = Instant::now();
                    let _ = app.emit("container-progress", Progress { id: &id, line });
                }
            },
        );
        finish(&app, &id, result.map_err(text));
    });
    Ok(())
}

/// Stops a project's container in the background.
pub fn start_stop(app: &AppHandle, id: &str) -> CmdResult<()> {
    let config = state(app).config.lock().expect("config lock").clone();
    let project = config.project(id).map_err(text)?.clone();
    begin(app, id, "Stopping")?;

    let app = app.clone();
    let id = id.to_string();
    std::thread::spawn(move || {
        let result = devcontainer::stop(state(&app).os, &project).map_err(text);
        finish(&app, &id, result);
    });
    Ok(())
}

/// Stops a running start or rebuild. The half-built image is left for
/// Docker to reuse next time.
pub fn cancel(app: &AppHandle, id: &str) -> CmdResult<()> {
    let child = {
        let st = state(app);
        let mut jobs = st.jobs.lock().expect("jobs lock");
        let job = jobs
            .running
            .get_mut(id)
            .ok_or("Nothing is running for this container.")?;
        job.cancelled = true;
        job.child.clone()
    };
    if let Some(child) = child {
        if let Ok(mut child) = child.lock() {
            let _ = child.kill();
        }
    }
    Ok(())
}

pub fn dismiss_error(app: &AppHandle, id: &str) {
    state(app).jobs.lock().expect("jobs lock").errors.remove(id);
}

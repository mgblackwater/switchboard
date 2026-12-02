//! What the window and the tray are shown: the config plus live status.

use serde::Serialize;
use switchboard_core::{desktop, devcontainer, env, shim, Config, Os};

use crate::AppState;

#[derive(Serialize)]
pub struct View {
    pub os: &'static str,
    pub profiles: Vec<ProfileView>,
    pub projects: Vec<ProjectView>,
    pub terminal: switchboard_core::TerminalApp,
    pub terminal_command: Option<String>,
    /// Terminals found on this computer.
    pub terminals: Vec<switchboard_core::TerminalApp>,
    pub cli_installed: bool,
    pub desktop_app: Option<String>,
    pub desktop_app_is_custom: bool,
    pub tools: Tools,
    /// Folders the user added for finding tools.
    pub tool_dirs: Vec<String>,
    /// Where terminals open unless a profile says otherwise. `None` is home.
    pub terminal_start_dir: Option<String>,
    pub shim_dir: String,
    pub shim_dir_on_path: bool,
}

#[derive(Serialize)]
pub struct ProfileView {
    pub id: String,
    pub name: String,
    pub color: String,
    /// False for the profile that maps to the logins already on the machine.
    pub isolated: bool,
    pub desktop_dir: Option<String>,
    pub code_dir: Option<String>,
    pub desktop_running: bool,
    pub shim_command: String,
    pub shim_installed: bool,
    /// This profile's own terminal start folder, if it has one.
    pub start_dir: Option<String>,
}

#[derive(Serialize)]
pub struct ProjectView {
    pub id: String,
    pub name: String,
    pub path: String,
    pub profile_id: String,
    pub status: devcontainer::Status,
    /// The folder has dev container files from an older app version.
    pub files_outdated: bool,
    /// Background work in progress for this container, if any.
    pub job: Option<crate::jobs::JobView>,
    /// Why the last start or stop failed, if it did.
    pub error: Option<String>,
}

#[derive(Serialize)]
pub struct Tools {
    pub docker: bool,
    pub docker_running: bool,
    pub devcontainer: bool,
    pub claude: bool,
}

/// Collects live status. Slow (process scan, `docker ps`), so only call it
/// off the main thread.
pub fn build(state: &AppState, config: &Config) -> View {
    let os = state.os;
    let running = desktop::detect_running(os, &config.profiles);
    let shim_dir = shim::bin_dir(os, &state.root).unwrap_or_else(|_| state.root.join("bin"));

    let docker = env::find_in_path("docker", os).is_some();
    let containers = if docker {
        devcontainer::list().ok()
    } else {
        None
    };

    let profiles = config
        .profiles
        .iter()
        .map(|p| ProfileView {
            id: p.id.clone(),
            name: p.name.clone(),
            color: p.color.clone(),
            isolated: p.desktop_data_dir.is_some() || p.code_config_dir.is_some(),
            desktop_dir: p.desktop_data_dir.as_ref().map(|d| d.display().to_string()),
            code_dir: p.code_config_dir.as_ref().map(|d| d.display().to_string()),
            desktop_running: running.contains(&p.id),
            shim_command: format!("claude-{}", p.id),
            shim_installed: shim_dir.join(shim::file_name(os, p)).is_file(),
            start_dir: p.start_dir.as_ref().map(|d| d.display().to_string()),
        })
        .collect();

    let jobs = state.jobs.lock().expect("jobs lock");
    let projects = config
        .projects
        .iter()
        .map(|p| ProjectView {
            id: p.id.clone(),
            name: p.name.clone(),
            path: p.path.display().to_string(),
            profile_id: p.profile_id.clone(),
            files_outdated: switchboard_core::template::is_outdated(&p.path),
            job: jobs.view(&p.id),
            error: jobs.error(&p.id),
            status: match &containers {
                Some(list) => devcontainer::status(os, p, list),
                None if !devcontainer::has_config(&p.path) => devcontainer::Status::NoConfig,
                None => devcontainer::Status::Unknown,
            },
        })
        .collect();

    let desktop_app = config
        .desktop_app_path
        .clone()
        .or_else(|| desktop::detect_app(os));

    View {
        os: match os {
            Os::Mac => "mac",
            Os::Windows => "windows",
            Os::Linux => "linux",
        },
        profiles,
        projects,
        terminal: config.terminal,
        terminal_command: config.terminal_command.clone(),
        terminals: switchboard_core::terminal::installed(os),
        cli_installed: shim_dir.join(shim::app_file_name(os)).is_file(),
        desktop_app: desktop_app.map(|p| p.display().to_string()),
        desktop_app_is_custom: config.desktop_app_path.is_some(),
        tools: Tools {
            docker,
            docker_running: containers.is_some(),
            devcontainer: env::find_in_path("devcontainer", os).is_some(),
            claude: env::find_in_path("claude", os).is_some(),
        },
        tool_dirs: config
            .tool_dirs
            .iter()
            .map(|d| d.display().to_string())
            .collect(),
        terminal_start_dir: config
            .terminal_start_dir
            .as_ref()
            .map(|d| d.display().to_string()),
        shim_dir_on_path: shim::is_on_path(&shim_dir),
        shim_dir: shim_dir.display().to_string(),
    }
}

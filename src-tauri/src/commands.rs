//! Commands the window can call. Each one is a thin wrapper: validate,
//! call the core crate, save, and return a fresh view.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use switchboard_core::terminal::Session;
use switchboard_core::{
    desktop, devcontainer, shim, store, template, terminal, Config, Profile, Project, TerminalApp,
};
use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt;

use crate::view::{self, View};
use crate::{state, tray};

pub type CmdResult<T> = Result<T, String>;

/// Set when the config file existed but could not be read at start-up.
pub struct LoadError(pub Option<String>);

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn snapshot(app: &AppHandle) -> Config {
    state(app).config.lock().expect("config lock").clone()
}

/// Applies `change` to a copy of the config and keeps it only if both the
/// change and the save succeed, so memory and disk never disagree.
fn mutate<T>(
    app: &AppHandle,
    change: impl FnOnce(&mut Config) -> switchboard_core::Result<T>,
) -> CmdResult<T> {
    use tauri::Manager;
    if let Some(problem) = &app.state::<LoadError>().0 {
        let st = state(app);
        return Err(format!(
            "The settings file could not be read, so changes are disabled to avoid overwriting it. \
             Fix or remove {} and restart. ({problem})",
            store::config_path(&st.root).display()
        ));
    }
    let st = state(app);
    let mut guard = st.config.lock().expect("config lock");
    let mut next = guard.clone();
    let out = change(&mut next).map_err(text)?;
    store::save(&st.root, &next).map_err(text)?;
    *guard = next;
    Ok(out)
}

/// Builds the view and brings the tray menu in line with it.
fn fresh_view(app: &AppHandle) -> View {
    let config = snapshot(app);
    let view = view::build(&state(app), &config);
    tray::refresh(app, &view);
    view
}

#[tauri::command(async)]
pub fn get_view(app: AppHandle) -> View {
    fresh_view(&app)
}

/// Looks for the helper tools again. A tool installed while the app is open
/// may live in a folder that was not on PATH at start-up, so the login
/// shell's PATH is read again first.
#[tauri::command(async)]
pub fn recheck_tools(app: AppHandle) -> View {
    let dirs = snapshot(&app).tool_dirs;
    switchboard_core::env::adopt_login_shell_path(state(&app).os, &dirs);
    fresh_view(&app)
}

/// Lets the user point at the folder that holds a tool the app cannot find.
/// Returns `None` if they cancelled the folder picker.
#[tauri::command(async)]
pub fn add_tool_folder(app: AppHandle) -> CmdResult<Option<View>> {
    let Some(folder) = app
        .dialog()
        .file()
        .blocking_pick_folder()
        .and_then(|p| p.into_path().ok())
    else {
        return Ok(None);
    };
    let dirs = mutate(&app, |config| {
        if !config.tool_dirs.contains(&folder) {
            config.tool_dirs.push(folder);
        }
        Ok(config.tool_dirs.clone())
    })?;
    switchboard_core::env::adopt_login_shell_path(state(&app).os, &dirs);
    Ok(Some(fresh_view(&app)))
}

// ---------------------------------------------------------------- profiles

#[tauri::command(async)]
pub fn add_profile(
    app: AppHandle,
    name: String,
    color: String,
    use_existing: bool,
) -> CmdResult<View> {
    let root = state(&app).root.clone();
    mutate(&app, |config| {
        let id = config.free_profile_id(&name);
        let profile = if use_existing {
            Profile::system_default(&id, name.trim(), &color)
        } else {
            Profile::isolated(&id, name.trim(), &color, &root)
        };
        config.upsert_profile(profile)
    })?;
    Ok(fresh_view(&app))
}

#[tauri::command(async)]
pub fn update_profile(
    app: AppHandle,
    id: String,
    name: String,
    color: String,
    start_dir: Option<String>,
) -> CmdResult<View> {
    let start_dir = chosen_start_dir(start_dir)?;
    mutate(&app, |config| {
        let mut profile = config.profile(&id)?.clone();
        profile.name = name.trim().to_string();
        profile.color = color;
        profile.start_dir = start_dir;
        config.upsert_profile(profile)
    })?;
    Ok(fresh_view(&app))
}

/// A start folder sent by the window: blank means "not set". A folder that
/// is set must exist now; if it disappears later, opening a terminal falls
/// back and says so.
fn chosen_start_dir(path: Option<String>) -> CmdResult<Option<PathBuf>> {
    let Some(path) = path
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
    else {
        return Ok(None);
    };
    switchboard_core::model::validate_start_dir(&path).map_err(text)?;
    if !path.is_dir() {
        return Err(format!("{} is not a folder that exists", path.display()));
    }
    Ok(Some(path))
}

/// Removes the profile from Switchboard. Its data folders, and so its
/// logins, are deliberately left on disk for the user to delete.
#[tauri::command(async)]
pub fn remove_profile(app: AppHandle, id: String) -> CmdResult<View> {
    let removed = mutate(&app, |config| config.remove_profile(&id))?;
    let st = state(&app);
    if let Ok(dir) = shim::bin_dir(st.os, &st.root) {
        let _ = shim::remove(st.os, &dir, &removed);
    }
    Ok(fresh_view(&app))
}

pub fn do_launch_desktop(app: &AppHandle, id: &str) -> CmdResult<()> {
    let config = snapshot(app);
    let profile = config.profile(id).map_err(text)?;
    desktop::launch(state(app).os, &config, profile).map_err(text)
}

#[tauri::command(async)]
pub fn launch_desktop(app: AppHandle, id: String) -> CmdResult<()> {
    do_launch_desktop(&app, &id)
}

/// Opens a terminal for the profile in its start folder. Returns a warning
/// when a configured start folder was missing and another one was used.
pub fn do_open_terminal(app: &AppHandle, id: &str, run_claude: bool) -> CmdResult<Option<String>> {
    let config = snapshot(app);
    let profile = config.profile(id).map_err(text)?;
    let home = store::home_dir();
    let start = terminal::start_dir(&config, profile, home.as_deref(), Path::is_dir);
    let session = Session {
        cwd: start.path.as_deref(),
        env: Vec::new(),
        run: run_claude.then(|| "claude".to_string()),
    };
    terminal::open(state(app).os, config.terminal_choice(), profile, &session).map_err(text)?;
    Ok(start.warning())
}

#[tauri::command(async)]
pub fn open_terminal(app: AppHandle, id: String, run_claude: bool) -> CmdResult<Option<String>> {
    do_open_terminal(&app, &id, run_claude)
}

/// The app-wide folder terminals open in. `None` goes back to the home folder.
#[tauri::command(async)]
pub fn set_terminal_start_dir(app: AppHandle, path: Option<String>) -> CmdResult<View> {
    let path = chosen_start_dir(path)?;
    mutate(&app, |config| {
        config.terminal_start_dir = path;
        Ok(())
    })?;
    Ok(fresh_view(&app))
}

#[tauri::command(async)]
pub fn install_shims(app: AppHandle) -> CmdResult<View> {
    let config = snapshot(&app);
    let st = state(&app);
    let dir = shim::bin_dir(st.os, &st.root).map_err(text)?;
    let exe = std::env::current_exe().ok();
    shim::install(st.os, &dir, &config.profiles, exe.as_deref()).map_err(text)?;
    Ok(fresh_view(&app))
}

// ---------------------------------------------------------------- settings

#[tauri::command(async)]
pub fn set_terminal(
    app: AppHandle,
    terminal: TerminalApp,
    custom_command: Option<String>,
) -> CmdResult<View> {
    let custom = custom_command
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty());
    if custom
        .as_ref()
        .is_some_and(|c| c.len() > 2000 || c.contains('\n'))
    {
        return Err(
            "The custom terminal command must be a single line of at most 2000 characters".into(),
        );
    }
    mutate(&app, |config| {
        config.terminal = terminal;
        // Keep a previously saved command when switching to another terminal
        // and back, unless a new one was supplied.
        if custom.is_some() || terminal == TerminalApp::Custom {
            config.terminal_command = custom;
        }
        Ok(())
    })?;
    Ok(fresh_view(&app))
}

#[tauri::command(async)]
pub fn set_desktop_app(app: AppHandle, path: Option<String>) -> CmdResult<View> {
    let path = path
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .map(PathBuf::from);
    if let Some(p) = &path {
        if !p.exists() {
            return Err(format!("{} does not exist", p.display()));
        }
    }
    mutate(&app, |config| {
        config.desktop_app_path = path;
        Ok(())
    })?;
    Ok(fresh_view(&app))
}

#[tauri::command(async)]
pub fn pick_folder(app: AppHandle) -> Option<String> {
    app.dialog()
        .file()
        .blocking_pick_folder()
        .and_then(|picked| picked.into_path().ok())
        .map(|path| path.display().to_string())
}

/// For pointing at the Claude Desktop app when auto-detection misses it.
#[tauri::command(async)]
pub fn pick_file(app: AppHandle) -> Option<String> {
    app.dialog()
        .file()
        .blocking_pick_file()
        .and_then(|picked| picked.into_path().ok())
        .map(|path| path.display().to_string())
}

// ---------------------------------------------------------------- projects

#[tauri::command(async)]
pub fn add_project(app: AppHandle, path: String, profile_id: String) -> CmdResult<View> {
    let path = PathBuf::from(path.trim());
    if !path.is_dir() {
        return Err(format!("{} is not a folder", path.display()));
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "project".to_string());
    mutate(&app, |config| {
        if config.projects.iter().any(|p| p.path == path) {
            return Err(switchboard_core::Error::Invalid(
                "That folder is already in the list".into(),
            ));
        }
        let id = config.free_project_id(&name);
        config.upsert_project(Project {
            id,
            name,
            path,
            profile_id,
        })
    })?;
    Ok(fresh_view(&app))
}

#[tauri::command(async)]
pub fn remove_project(app: AppHandle, id: String) -> CmdResult<View> {
    mutate(&app, |config| config.remove_project(&id))?;
    Ok(fresh_view(&app))
}

#[tauri::command(async)]
pub fn set_project_profile(app: AppHandle, id: String, profile_id: String) -> CmdResult<View> {
    mutate(&app, |config| {
        let mut project = config.project(&id)?.clone();
        project.profile_id = profile_id;
        config.upsert_project(project)
    })?;
    Ok(fresh_view(&app))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateRequest {
    firewall: bool,
    disable_bypass: bool,
    extra_domains: Vec<String>,
    overwrite: bool,
}

#[tauri::command(async)]
pub fn scaffold_devcontainer(
    app: AppHandle,
    id: String,
    request: TemplateRequest,
) -> CmdResult<View> {
    let config = snapshot(&app);
    let project = config.project(&id).map_err(text)?;
    let options = template::Options {
        firewall: request.firewall,
        disable_bypass: request.disable_bypass,
        extra_domains: request.extra_domains,
    };
    template::scaffold(&project.path, &options, request.overwrite).map_err(text)?;
    Ok(fresh_view(&app))
}

/// Starts or rebuilds in the background and returns at once. Progress
/// arrives through `container-progress` events and in later views.
#[tauri::command(async)]
pub fn container_up(app: AppHandle, id: String, rebuild: bool) -> CmdResult<View> {
    crate::jobs::start_up(&app, &id, rebuild)?;
    Ok(fresh_view(&app))
}

#[tauri::command(async)]
pub fn container_stop(app: AppHandle, id: String) -> CmdResult<View> {
    crate::jobs::start_stop(&app, &id)?;
    Ok(fresh_view(&app))
}

#[tauri::command(async)]
pub fn container_cancel(app: AppHandle, id: String) -> CmdResult<View> {
    crate::jobs::cancel(&app, &id)?;
    Ok(fresh_view(&app))
}

#[tauri::command(async)]
pub fn dismiss_container_error(app: AppHandle, id: String) -> View {
    crate::jobs::dismiss_error(&app, &id);
    fresh_view(&app)
}

/// Rebuilds the tray menu from current state. Called when background work
/// finishes, where no command is returning a view.
pub fn refresh_tray(app: &AppHandle) {
    let _ = fresh_view(app);
}

/// What to run inside the container. An enum, not free text, so the window
/// cannot be used to run an arbitrary command line.
#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum ShellTarget {
    Claude,
    Bash,
}

pub fn do_container_shell(app: &AppHandle, id: &str, target: ShellTarget) -> CmdResult<()> {
    let config = snapshot(app);
    let project = config.project(id).map_err(text)?;
    let profile = config.profile(&project.profile_id).map_err(text)?;
    let command = match target {
        ShellTarget::Claude => "claude",
        ShellTarget::Bash => "bash",
    };
    devcontainer::open_shell(
        state(app).os,
        config.terminal_choice(),
        project,
        profile,
        command,
    )
    .map_err(text)
}

#[tauri::command(async)]
pub fn container_shell(app: AppHandle, id: String, target: ShellTarget) -> CmdResult<()> {
    do_container_shell(&app, &id, target)
}

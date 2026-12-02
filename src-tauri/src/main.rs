// Hide the console window that Windows would otherwise open in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cli;
mod commands;
mod jobs;
mod tray;
mod view;

use std::path::PathBuf;
use std::sync::Mutex;

use switchboard_core::{env, store, Config, Os};
use tauri::{Manager, WindowEvent};

/// Shared state. The config lock is only ever held for short in-memory
/// work; anything slow (Docker, launching apps) runs on a copy.
pub struct AppState {
    pub os: Os,
    pub root: PathBuf,
    pub config: Mutex<Config>,
    /// What the tray menu currently shows, to skip needless rebuilds.
    pub tray_signature: Mutex<String>,
    /// Container work running in the background.
    pub jobs: Mutex<jobs::Jobs>,
}

fn main() {
    let os = Os::current();
    let root = store::data_root().expect("no user data directory on this system");

    // With arguments this is the command line, and no window is opened.
    // (macOS may pass a -psn_... argument when starting an app from Finder.)
    let args: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| !a.starts_with("-psn_"))
        .collect();
    if !args.is_empty() {
        std::process::exit(cli::run(&args, os, &root));
    }

    // A config file that cannot be parsed is kept on disk untouched and the
    // error is shown in the window, so nothing is silently overwritten.
    let (config, load_error) = match store::load(&root) {
        Ok(config) => (config, None),
        Err(e) => (Config::default(), Some(e.to_string())),
    };

    // Must happen before any tool lookup: see `adopt_login_shell_path`.
    env::adopt_login_shell_path(os, &config.tool_dirs);

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            tray::show_main_window(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            os,
            root,
            config: Mutex::new(config),
            tray_signature: Mutex::new(String::new()),
            jobs: Mutex::new(jobs::Jobs::default()),
        })
        .manage(commands::LoadError(load_error))
        .invoke_handler(tauri::generate_handler![
            commands::get_view,
            commands::recheck_tools,
            commands::add_tool_folder,
            commands::add_profile,
            commands::update_profile,
            commands::remove_profile,
            commands::launch_desktop,
            commands::open_terminal,
            commands::install_shims,
            commands::set_terminal,
            commands::set_desktop_app,
            commands::set_terminal_start_dir,
            commands::pick_folder,
            commands::pick_file,
            commands::add_project,
            commands::remove_project,
            commands::set_project_profile,
            commands::scaffold_devcontainer,
            commands::container_up,
            commands::container_stop,
            commands::container_cancel,
            commands::dismiss_container_error,
            commands::container_shell,
        ])
        .setup(|app| {
            tray::create(app.handle())?;
            Ok(())
        })
        // Closing the window keeps the app in the tray; Quit is in the menu.
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("failed to start Switchboard");
}

/// Convenience for commands and the tray.
pub fn state(app: &tauri::AppHandle) -> tauri::State<'_, AppState> {
    app.state::<AppState>()
}

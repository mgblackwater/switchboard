//! Tray (menu bar) icon with one submenu per profile and per project.

use tauri::menu::{Menu, MenuBuilder, SubmenuBuilder};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, Wry};

use crate::commands::{self, ShellTarget};
use crate::state;
use crate::view::View;

const TRAY_ID: &str = "main";

pub fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Creates the tray with a minimal menu, then fills it in from a background
/// thread, because collecting status runs `docker ps` and must not delay
/// start-up.
pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let menu = base_menu(app)?;
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("Switchboard")
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| on_menu(app, event.id().as_ref()));
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;

    let handle = app.clone();
    std::thread::spawn(move || {
        let config = state(&handle).config.lock().expect("config lock").clone();
        let view = crate::view::build(&state(&handle), &config);
        refresh(&handle, &view);
    });
    Ok(())
}

fn base_menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    MenuBuilder::new(app)
        .text("show", "Open Switchboard")
        .separator()
        .text("quit", "Quit")
        .build()
}

/// One entry of the tray menu, as plain data so it can be handed to the
/// main thread, where menus have to be built.
struct Entry {
    label: String,
    items: Vec<(String, &'static str)>,
}

/// Rebuilds the tray menu if what it would show has changed.
pub fn refresh(app: &AppHandle, view: &View) {
    let mut profiles = Vec::new();
    for p in &view.profiles {
        let mark = if p.desktop_running { "\u{25CF} " } else { "" };
        profiles.push(Entry {
            label: format!("{mark}{}", p.name),
            items: vec![
                (format!("claude:{}", p.id), "Claude Code"),
                (format!("desktop:{}", p.id), "Claude Desktop"),
                (format!("term:{}", p.id), "Empty terminal"),
            ],
        });
    }
    let mut projects = Vec::new();
    for p in &view.projects {
        use switchboard_core::devcontainer::Status;
        if let Some(job) = &p.job {
            // Busy: show what it is doing, with nothing to click.
            projects.push(Entry {
                label: format!("{} ({}…)", p.name, job.action.to_lowercase()),
                items: Vec::new(),
            });
            continue;
        }
        let (suffix, items): (&str, Vec<(String, &'static str)>) = match p.status {
            Status::Running => (
                " (running)",
                vec![
                    (format!("cclaude:{}", p.id), "Open Claude Code in container"),
                    (format!("cstop:{}", p.id), "Stop container"),
                ],
            ),
            Status::Stopped | Status::NotCreated => {
                ("", vec![(format!("cup:{}", p.id), "Start container")])
            }
            Status::NoConfig | Status::Unknown => continue,
        };
        projects.push(Entry {
            label: format!("{}{suffix}", p.name),
            items,
        });
    }

    let signature = profiles
        .iter()
        .chain(&projects)
        .map(|e| {
            format!(
                "{}|{}",
                e.label,
                e.items
                    .iter()
                    .map(|i| i.0.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    {
        let st = state(app);
        let mut current = st.tray_signature.lock().expect("tray lock");
        if *current == signature {
            return;
        }
        *current = signature;
    }

    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Ok(menu) = full_menu(&handle, &profiles, &projects) {
            if let Some(tray) = handle.tray_by_id(TRAY_ID) {
                let _ = tray.set_menu(Some(menu));
            }
        }
    });
}

fn full_menu(app: &AppHandle, profiles: &[Entry], projects: &[Entry]) -> tauri::Result<Menu<Wry>> {
    let mut menu = MenuBuilder::new(app);
    for group in [profiles, projects] {
        if group.is_empty() {
            continue;
        }
        for entry in group {
            let mut sub = SubmenuBuilder::new(app, &entry.label);
            for (id, label) in &entry.items {
                sub = sub.text(id.as_str(), *label);
            }
            menu = menu.item(&sub.build()?);
        }
        menu = menu.separator();
    }
    menu.text("show", "Open Switchboard")
        .separator()
        .text("quit", "Quit")
        .build()
}

fn on_menu(app: &AppHandle, id: &str) {
    match id {
        "show" => show_main_window(app),
        "quit" => app.exit(0),
        other => {
            let Some((action, target)) = other.split_once(':') else {
                return;
            };
            let (app, action, target) = (app.clone(), action.to_string(), target.to_string());
            // Launching apps and Docker can take a while; keep the UI free.
            std::thread::spawn(move || {
                // Ok(Some(text)) is a warning: it worked, but not quite as set up.
                let result = match action.as_str() {
                    "desktop" => commands::do_launch_desktop(&app, &target).map(|()| None),
                    "term" => commands::do_open_terminal(&app, &target, false),
                    "claude" => commands::do_open_terminal(&app, &target, true),
                    "cup" => crate::jobs::start_up(&app, &target, false).map(|()| None),
                    "cstop" => crate::jobs::start_stop(&app, &target).map(|()| None),
                    "cclaude" => commands::do_container_shell(&app, &target, ShellTarget::Claude)
                        .map(|()| None),
                    _ => Ok(None),
                };
                match result {
                    // The window listens for these and reloads or shows the message.
                    Ok(None) => {
                        let _ = app.emit("state-changed", ());
                    }
                    Ok(Some(warning)) => {
                        show_main_window(&app);
                        let _ = app.emit("action-notice", warning);
                    }
                    Err(message) => {
                        show_main_window(&app);
                        let _ = app.emit("action-error", message);
                    }
                }
            });
        }
    }
}

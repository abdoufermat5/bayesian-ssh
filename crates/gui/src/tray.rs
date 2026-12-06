use std::process::Command;
use std::time::Duration;

use tauri::{
    AppHandle, Emitter, Manager, include_image,
    menu::{Menu, MenuBuilder, MenuItemBuilder, SubmenuBuilder},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

// Tray icons must stay small; use the dedicated 32x32 asset instead of the 512px window icon.
const TRAY_ICON: tauri::image::Image<'static> = include_image!("icons/32x32.png");

use crate::commands::{
    CommandError, PtyState, close_all_ptys_and_wait, open_db_and_config, run_blocking,
    stop_all_tunnels,
};

/// Lightweight startup tray menu built with zero database or disk I/O so the
/// main window paints immediately. The host list is populated asynchronously
/// right after setup via [`refresh_tray_menu`].
fn build_static_tray_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let show_i = MenuItemBuilder::new("Open Bayesian SSH")
        .id("show")
        .build(app)?;
    let quit_i = MenuItemBuilder::new("Quit").id("quit").build(app)?;

    MenuBuilder::new(app)
        .item(&show_i)
        .separator()
        .item(&quit_i)
        .build()
}

pub fn build_tray_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let show_i = MenuItemBuilder::new("Open Bayesian SSH")
        .id("show")
        .build(app)?;
    let quit_i = MenuItemBuilder::new("Quit").id("quit").build(app)?;

    let mut submenu_builder = SubmenuBuilder::new(app, "Quick Connect");
    let mut has_connections = false;

    if let Ok((db, _config)) = open_db_and_config()
        && let Ok(conns) = db.list_connections(None, false)
    {
        for conn in conns.iter().take(10) {
            let id = format!("connect:{}", conn.name);
            if let Ok(item) = MenuItemBuilder::new(&conn.name).id(id).build(app) {
                submenu_builder = submenu_builder.item(&item);
                has_connections = true;
            }
        }
    }

    if !has_connections
        && let Ok(item) = MenuItemBuilder::new("No Servers Configured")
            .id("no_servers")
            .enabled(false)
            .build(app)
    {
        submenu_builder = submenu_builder.item(&item);
    }

    let submenu = submenu_builder.build()?;

    let menu = MenuBuilder::new(app)
        .item(&show_i)
        .separator()
        .item(&submenu)
        .separator()
        .item(&quit_i)
        .build()?;

    Ok(menu)
}

pub fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let menu = build_static_tray_menu(app)?;

    // Fixed id so `refresh_tray_menu` can find it via `tray_by_id("default")`;
    // `TrayIconBuilder::new()` would assign a random "<pid>-<n>" id instead.
    let _tray = TrayIconBuilder::with_id("default")
        .tooltip("Bayesian SSH")
        .icon(TRAY_ICON.clone())
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| {
            let id = event.id.as_ref();
            if id == "show" {
                show_main_window(app);
            } else if id == "quit" {
                let app = app.clone();
                tauri::async_runtime::spawn_blocking(move || quit_application(&app));
            } else if let Some(host_name) = id.strip_prefix("connect:") {
                show_main_window(app);
                let _ = app.emit::<String>("connect-host", host_name.to_string());
            }
        })
        .on_tray_icon_event(|tray: &tauri::tray::TrayIcon<tauri::Wry>, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        })
        .build(app)?;

    // Populate the Quick Connect host list on Tokio's blocking pool right after
    // setup so SQLite open + list_connections never stall window creation.
    let app_handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _ = refresh_tray_menu_blocking(&app_handle);
    });

    Ok(())
}

pub fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub fn quit_application(app: &AppHandle) {
    if let Some(state) = app.try_state::<PtyState>() {
        let active_count = state.lock_sessions().len();
        if active_count > 0 {
            show_main_window(app);
            let _ = app.emit("prompt-quit-confirm", ());
            return;
        }
        close_all_ptys_and_wait(app.clone(), &state, Duration::from_secs(2));
    }
    stop_all_tunnels(app);
    app.exit(0);
}

pub fn force_quit_application(app: &AppHandle) {
    if let Some(state) = app.try_state::<PtyState>() {
        close_all_ptys_and_wait(app.clone(), &state, Duration::from_secs(2));
    }
    stop_all_tunnels(app);
    app.exit(0);
}

fn refresh_tray_menu_blocking(app: &AppHandle) -> Result<(), CommandError> {
    if let Some(tray) = app.tray_by_id("default") {
        let menu = build_tray_menu(app)?;
        let _ = tray.set_menu(Some(menu));
    }
    Ok(())
}

// Reads the database on Tokio's blocking pool; menu updates are marshalled to
// the main thread by Tauri.
#[tauri::command]
pub async fn refresh_tray_menu(app: AppHandle) -> Result<(), CommandError> {
    run_blocking(move || refresh_tray_menu_blocking(&app)).await
}

fn spawn_and_reap(mut cmd: Command) -> std::io::Result<()> {
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

pub(crate) fn send_desktop_notification_blocking(
    title: String,
    body: String,
) -> Result<(), CommandError> {
    // Strip control characters that could break the shell/script wrappers below.
    let title: String = title.chars().filter(|c| !c.is_control()).collect();
    let body: String = body.chars().filter(|c| !c.is_control()).collect();

    #[cfg(target_os = "linux")]
    {
        let mut cmd = Command::new("notify-send");
        cmd.arg("-a")
            .arg("Bayesian SSH")
            .arg("--")
            .arg(&title)
            .arg(&body);
        spawn_and_reap(cmd)?;
    }
    #[cfg(target_os = "macos")]
    {
        // Escape for AppleScript string literals.
        let script = format!(
            "display notification \"{}\" with title \"{}\"",
            body.replace('\\', "\\\\").replace('"', "\\\""),
            title.replace('\\', "\\\\").replace('"', "\\\"")
        );
        let mut cmd = Command::new("osascript");
        cmd.arg("-e").arg(&script);
        let _ = spawn_and_reap(cmd);
    }
    #[cfg(target_os = "windows")]
    {
        // Pass untrusted text through environment variables instead of
        // interpolating into the PowerShell script (prevents Unicode smart-quote
        // and escape bypasses).
        const SCRIPT: &str = "\
            [void][System.Reflection.Assembly]::LoadWithPartialName('System.Windows.Forms'); \
            $objNotifyIcon = New-Object System.Windows.Forms.NotifyIcon; \
            $objNotifyIcon.Icon = [System.Drawing.SystemIcons]::Information; \
            $objNotifyIcon.BalloonTipText = $env:BSSH_NOTIFY_BODY; \
            $objNotifyIcon.BalloonTipTitle = $env:BSSH_NOTIFY_TITLE; \
            $objNotifyIcon.Visible = $True; \
            $objNotifyIcon.ShowBalloonTip(5000)";
        let mut cmd = Command::new("powershell");
        cmd.arg("-NoProfile")
            .arg("-NonInteractive")
            .arg("-Command")
            .arg(SCRIPT)
            .env("BSSH_NOTIFY_TITLE", &title)
            .env("BSSH_NOTIFY_BODY", &body);
        let _ = spawn_and_reap(cmd);
    }
    Ok(())
}

#[tauri::command]
pub async fn send_desktop_notification(title: String, body: String) -> Result<(), CommandError> {
    run_blocking(move || send_desktop_notification_blocking(title, body)).await
}

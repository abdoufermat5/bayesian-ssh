//! Binary entrypoint for Bayesian SSH v3 (`bayesian-ssh-gpui`).

mod single_instance;

use std::collections::HashSet;
use std::time::Duration;

use bayesian_ssh_gpui::components::window_chrome::MainWindowCloseHandler;
use bayesian_ssh_gpui::{
    BsshWorkspace, EmbeddedAssets, TrayCommand, TrayHandle, TraySnapshot, bind_workspace_keys,
    client_window_options, register_embedded_fonts,
};
use bssh_gui_core::events::WorkspaceMode;
use gpui::{
    AnyWindowHandle, App, AsyncApp, Bounds, Entity, Global, QuitMode, Window, WindowBounds,
    WindowHandle, WindowId, WindowOptions, prelude::*, px, size,
};
use tracing_subscriber::EnvFilter;

const APP_ID: &str = "dev.bayesian.ssh.v3";
const MAX_TRAY_RECENT_HOSTS: usize = 6;
const TRAY_SNAPSHOT_SYNC_INTERVAL: Duration = Duration::from_millis(1500);

/// Application-wide system tray & main-window lifecycle state.
struct AppTrayState {
    _instance_guard: Option<single_instance::InstanceGuard>,
    tray: Option<TrayHandle>,
    quitting: bool,
    reopening: bool,
    main_window: Option<WindowHandle<BsshWorkspace>>,
    last_bounds: Option<WindowBounds>,
    workspace: Entity<BsshWorkspace>,
    last_snapshot: TraySnapshot,
    notified_hidden_once: bool,
}

impl Global for AppTrayState {}

fn main_window_options(bounds: Bounds<gpui::Pixels>) -> WindowOptions {
    client_window_options(bounds, size(px(960.0), px(620.0)), APP_ID)
}

fn compute_tray_snapshot(ws: &BsshWorkspace, window_visible: bool) -> TraySnapshot {
    let sessions = ws.core.sessions.list_sessions();
    let session_count = sessions.len();
    let tunnel_count = ws
        .core
        .tunnels
        .iter()
        .filter(|t| t.active || ws.core.live_tunnels.is_active(t.id))
        .count();
    let agent_busy = sessions
        .iter()
        .any(|s| ws.core.ai_control.agent_session_state(s.id).busy);

    let mut recent_hosts = Vec::with_capacity(MAX_TRAY_RECENT_HOSTS);
    let mut seen = HashSet::with_capacity(MAX_TRAY_RECENT_HOSTS);

    for entry in &ws.core.session_history {
        if recent_hosts.len() >= MAX_TRAY_RECENT_HOSTS {
            break;
        }
        if let Some(item) = ws
            .core
            .fleet
            .iter()
            .find(|f| f.name == entry.host || f.host_uri == entry.host)
            && seen.insert(item.id)
        {
            recent_hosts.push((item.id, item.name.clone()));
        }
    }

    for item in &ws.core.fleet {
        if recent_hosts.len() >= MAX_TRAY_RECENT_HOSTS {
            break;
        }
        if seen.insert(item.id) {
            recent_hosts.push((item.id, item.name.clone()));
        }
    }

    TraySnapshot {
        window_visible,
        session_count,
        tunnel_count,
        agent_busy,
        recent_hosts,
    }
}

/// Pushes an updated [`TraySnapshot`] to the active tray only when fields actually changed.
fn sync_tray_snapshot(cx: &mut App) {
    let Some((ws, window_visible, has_tray)) = cx.try_global::<AppTrayState>().map(|state| {
        (
            state.workspace.clone(),
            state.main_window.is_some(),
            state.tray.is_some() && !state.quitting,
        )
    }) else {
        return;
    };

    if !has_tray {
        return;
    }

    let snapshot = compute_tray_snapshot(ws.read(cx), window_visible);
    cx.update_global::<AppTrayState, _>(|state, _| {
        if state.last_snapshot != snapshot {
            state.last_snapshot = snapshot.clone();
            if let Some(tray) = state.tray.as_ref() {
                tray.update_snapshot(snapshot);
            }
        }
    });
}

fn shutdown_tray_handle(cx: &mut App) {
    if cx.try_global::<AppTrayState>().is_none() {
        return;
    }
    let (handle, guard) = cx.update_global::<AppTrayState, _>(|state, _| {
        state.quitting = true;
        (state.tray.take(), state._instance_guard.take())
    });
    if let Some(handle) = handle {
        handle.shutdown();
    }
    if let Some(guard) = guard {
        guard.cleanup();
    }
}

/// Cleanly shuts down the tray icon, detached popouts, tunnels, and PTY sessions before quitting.
fn quit_application(cx: &mut App) {
    let already_quitting = cx
        .try_global::<AppTrayState>()
        .is_some_and(|state| state.quitting);
    if already_quitting {
        return;
    }

    let workspace = cx
        .try_global::<AppTrayState>()
        .map(|state| state.workspace.clone());

    if cx.try_global::<AppTrayState>().is_some() {
        let (tray, guard) = cx.update_global::<AppTrayState, _>(|state, _| {
            state.quitting = true;
            state.main_window = None;
            (state.tray.take(), state._instance_guard.take())
        });
        if let Some(tray) = tray {
            tray.shutdown();
        }
        if let Some(guard) = guard {
            guard.cleanup();
        }
    }

    if let Some(ws) = workspace {
        let detached: Vec<AnyWindowHandle> = ws
            .read(cx)
            .detached_windows
            .values()
            .map(|handle| (*handle).into())
            .collect();
        for handle in detached {
            let _ = cx.update_window(handle, |_, window, _| window.remove_window());
        }

        ws.update(cx, |ws, _cx| {
            ws.core.live_tunnels.stop_all();
            let sessions = ws.core.sessions.list_sessions();
            for session in sessions {
                ws.core.sessions.close_session(session.id);
            }
        });
    }

    cx.quit();
}

/// Handles a close request for the main window (OS close or custom titlebar `×` button).
///
/// With `QuitMode::Explicit`, GPUI's Linux event loop stays alive with 0 open windows,
/// so removing the main window cleanly hides it to the system tray while preserving all
/// live SSH PTYs, tunnels, and AI agent state inside `Entity<BsshWorkspace>`.
fn handle_main_window_close_request(window: &mut Window, cx: &mut App) -> bool {
    let Some((ws, should_hide_to_tray)) = cx.try_global::<AppTrayState>().map(|state| {
        let hide = !state.quitting
            && state.tray.is_some()
            && state.workspace.read(cx).core.settings.close_to_tray;
        (state.workspace.clone(), hide)
    }) else {
        // Tray lifecycle not yet initialized: allow close and quit cleanly.
        cx.quit();
        return true;
    };

    if should_hide_to_tray {
        let bounds = window.window_bounds();
        let notify_once = cx.update_global::<AppTrayState, _>(|state, _| {
            state.last_bounds = Some(bounds);
            state.main_window = None;
            let first_time = !state.notified_hidden_once;
            state.notified_hidden_once = true;
            first_time
        });

        if notify_once {
            ws.update(cx, |ws, cx| {
                ws.push_toast("Bayesian SSH is running in the system tray");
                cx.notify();
            });
        }

        sync_tray_snapshot(cx);
        tracing::info!("Main window closed to system tray");
        return true;
    }

    quit_application(cx);
    true
}

/// Intercepts the custom titlebar close button (`window_chrome.rs`) only for the main window.
/// Detached terminal popout windows return `true` immediately so they close normally.
fn handle_chrome_close_button(window: &mut Window, cx: &mut App) -> bool {
    let is_main_window = cx
        .try_global::<AppTrayState>()
        .and_then(|state| state.main_window)
        .is_some_and(|handle| handle.window_id() == window.window_handle().window_id());

    if !is_main_window {
        return true;
    }

    handle_main_window_close_request(window, cx)
}

/// Syncs `AppTrayState` if the main window closes outside the normal `should_close` path.
fn handle_window_closed(closed_id: WindowId, cx: &mut App) {
    let Some((was_main, should_quit)) = cx.try_global::<AppTrayState>().map(|state| {
        let was_main = state
            .main_window
            .is_some_and(|handle| handle.window_id() == closed_id);
        let should_quit = was_main
            && !state.quitting
            && (state.tray.is_none() || !state.workspace.read(cx).core.settings.close_to_tray);
        (was_main, should_quit)
    }) else {
        return;
    };

    if !was_main {
        return;
    }

    cx.update_global::<AppTrayState, _>(|state, _| {
        state.main_window = None;
    });

    if should_quit {
        quit_application(cx);
    } else {
        sync_tray_snapshot(cx);
    }
}

/// Reopens the main window backed by the existing `Entity<BsshWorkspace>`.
fn reopen_main_window(cx: &mut App) {
    let Some((ws, saved_bounds, already_reopening)) = cx
        .try_global::<AppTrayState>()
        .map(|state| (state.workspace.clone(), state.last_bounds, state.reopening))
    else {
        return;
    };

    if already_reopening {
        return;
    }

    cx.update_global::<AppTrayState, _>(|state, _| {
        state.reopening = true;
    });

    let default_bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
    let mut options = main_window_options(default_bounds);
    if let Some(bounds) = saved_bounds {
        options.window_bounds = Some(bounds);
    }

    let open_task = cx.open_window(options, move |window, cx| {
        let focus_handle = ws.read(cx).focus_handle.clone();
        window.focus(&focus_handle, cx);
        window.on_window_should_close(cx, handle_main_window_close_request);
        ws
    });

    cx.spawn(async move |cx: &mut AsyncApp| {
        let result = open_task.await;
        cx.update(|cx| match result {
            Ok(handle) => {
                let _ = handle.update(cx, |ws, window, cx| {
                    window.focus(&ws.focus_handle, cx);
                    window.activate_window();
                    ws.wake_animations();
                    cx.notify();
                });
                cx.update_global::<AppTrayState, _>(|state, _| {
                    state.main_window = Some(handle);
                    state.reopening = false;
                });
                cx.activate(true);
                sync_tray_snapshot(cx);
            }
            Err(err) => {
                tracing::error!(error = %err, "failed to reopen main window from system tray");
                cx.update_global::<AppTrayState, _>(|state, _| {
                    state.reopening = false;
                });
            }
        });
    })
    .detach();
}

/// Ensures the main window is open and raised to the foreground.
fn ensure_main_window_visible(cx: &mut App) {
    let existing = cx
        .try_global::<AppTrayState>()
        .and_then(|state| state.main_window);

    if let Some(handle) = existing {
        let activated = handle
            .update(cx, |ws, window, cx| {
                window.activate_window();
                window.focus(&ws.focus_handle, cx);
                ws.wake_animations();
                cx.notify();
            })
            .is_ok();
        if activated {
            cx.activate(true);
            return;
        }
        cx.update_global::<AppTrayState, _>(|state, _| {
            state.main_window = None;
        });
    }

    reopen_main_window(cx);
}

fn handle_tray_command(cmd: TrayCommand, cx: &mut App) {
    let Some(ws) = cx
        .try_global::<AppTrayState>()
        .map(|state| state.workspace.clone())
    else {
        return;
    };

    match cmd {
        TrayCommand::ShowWindow | TrayCommand::ToggleOrShowWindow => {
            ensure_main_window_visible(cx);
        }
        TrayCommand::NewLocalShell => {
            ensure_main_window_visible(cx);
            ws.update(cx, |ws, cx| {
                if let Err(err) = ws.core.spawn_local_shell("shell") {
                    ws.push_toast(format!("Failed to open local shell: {err}"));
                }
                ws.wake_animations();
                cx.notify();
            });
            sync_tray_snapshot(cx);
        }
        TrayCommand::ConnectHost(host_id) => {
            ensure_main_window_visible(cx);
            ws.update(cx, |ws, cx| {
                match ws.core.connect_fleet_item(host_id) {
                    Ok(_) => {
                        ws.core.set_mode(WorkspaceMode::Focus);
                    }
                    Err(err) => {
                        ws.push_toast(format!("Connect failed: {err}"));
                    }
                }
                ws.wake_animations();
                cx.notify();
            });
            sync_tray_snapshot(cx);
        }
        TrayCommand::StopActiveAgent => {
            stop_active_agent(ws, cx);
            sync_tray_snapshot(cx);
        }
        TrayCommand::OpenSettings => {
            ensure_main_window_visible(cx);
            ws.update(cx, |ws, cx| {
                ws.core.set_mode(WorkspaceMode::Settings);
                ws.wake_animations();
                cx.notify();
            });
        }
        TrayCommand::Quit => {
            quit_application(cx);
        }
    }
}

fn stop_active_agent(ws: Entity<BsshWorkspace>, cx: &mut App) {
    ws.update(cx, |ws, cx| {
        let mut stopped_any = false;

        if let Some(sid) = ws.core.active_session_id()
            && ws.core.ai_control.agent_session_state(sid).busy
        {
            ws.core.ai_control.stop_agent_turn(sid);
            stopped_any = true;
        }

        if !stopped_any {
            for session in ws.core.sessions.list_sessions() {
                if ws.core.ai_control.agent_session_state(session.id).busy {
                    ws.core.ai_control.stop_agent_turn(session.id);
                    stopped_any = true;
                }
            }
        }

        if !stopped_any && let Some(sid) = ws.core.active_session_id() {
            ws.core.ai_control.stop_agent_turn(sid);
        }

        ws.wake_animations();
        cx.notify();
    });
}

fn start_tray_tasks(
    tray_handle: TrayHandle,
    mut cmd_rx: tokio::sync::mpsc::UnboundedReceiver<TrayCommand>,
    cx: &mut App,
) {
    let quitting = cx
        .try_global::<AppTrayState>()
        .is_none_or(|state| state.quitting);
    if quitting {
        tray_handle.shutdown();
        return;
    }

    cx.update_global::<AppTrayState, _>(|state, _| {
        state.tray = Some(tray_handle);
    });
    sync_tray_snapshot(cx);

    cx.spawn(async move |cx: &mut AsyncApp| {
        while let Some(cmd) = cmd_rx.recv().await {
            cx.update(|cx| handle_tray_command(cmd, cx));
        }
    })
    .detach();

    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.background_executor()
                .timer(TRAY_SNAPSHOT_SYNC_INTERVAL)
                .await;
            let keep_running = cx.update(|cx| {
                let alive = cx
                    .try_global::<AppTrayState>()
                    .is_some_and(|state| !state.quitting && state.tray.is_some());
                if !alive {
                    return false;
                }
                sync_tray_snapshot(cx);
                true
            });
            if !keep_running {
                break;
            }
        }
    })
    .detach();
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("warn,bayesian_ssh_gpui=info")),
        )
        .init();

    let (instance_guard, mut activate_rx) = match single_instance::acquire_or_activate() {
        Ok(single_instance::AcquireOutcome::Primary { guard, rx }) => (Some(guard), Some(rx)),
        Ok(single_instance::AcquireOutcome::ForwardedToExisting) => {
            tracing::info!("Bayesian SSH is already running — focusing existing window");
            return;
        }
        Err(err) => {
            tracing::warn!(error = %err, "single-instance lock unavailable; continuing startup");
            (None, None)
        }
    };

    // `QuitMode::Explicit` keeps GPUI's Linux event loop alive when the main window is
    // closed to the system tray (0 open windows); real exits call `quit_application(cx)`.
    gpui_platform::application()
        .with_quit_mode(QuitMode::Explicit)
        .with_assets(EmbeddedAssets)
        .run(move |cx: &mut App| {
            register_embedded_fonts(cx);
            bind_workspace_keys(cx);
            cx.set_global(MainWindowCloseHandler::new(handle_chrome_close_button));
            cx.on_window_closed(|cx, closed_id| handle_window_closed(closed_id, cx))
                .detach();
            cx.on_app_quit(|cx| {
                shutdown_tray_handle(cx);
                async {}
            })
            .detach();

            let bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
            let open_task = cx.open_window(main_window_options(bounds), |window, cx| {
                let ws = cx.new(|cx| BsshWorkspace::new(window, cx));
                window.on_window_should_close(cx, handle_main_window_close_request);
                ws
            });

            let mut guard_slot = instance_guard;
            let activate_rx_slot = activate_rx.take();

            cx.spawn(async move |cx: &mut AsyncApp| {
                let main_handle = match open_task.await {
                    Ok(handle) => handle,
                    Err(err) => {
                        tracing::error!(error = %err, "failed to open main Bayesian SSH window");
                        cx.update(|cx| cx.quit());
                        return;
                    }
                };

                let initial_snapshot = cx.update(|cx| {
                    let Ok(ws) = cx.read_window(&main_handle, |ws, _| ws) else {
                        return None;
                    };
                    let snapshot = compute_tray_snapshot(ws.read(cx), true);
                    cx.set_global(AppTrayState {
                        _instance_guard: guard_slot.take(),
                        tray: None,
                        quitting: false,
                        reopening: false,
                        main_window: Some(main_handle),
                        last_bounds: None,
                        workspace: ws,
                        last_snapshot: snapshot.clone(),
                        notified_hidden_once: false,
                    });
                    Some(snapshot)
                });

                // Bring existing window forward whenever another `bssh gui` or launcher starts.
                if let Some(mut rx) = activate_rx_slot {
                    cx.spawn(async move |cx: &mut AsyncApp| {
                        while rx.recv().await.is_some() {
                            cx.update(|cx| handle_tray_command(TrayCommand::ShowWindow, cx));
                        }
                    })
                    .detach();
                }

                let Some(initial_snapshot) = initial_snapshot else {
                    return;
                };

                // Spawn DBus StatusNotifierItem off the UI thread so startup never blocks
                // on headless or slow session buses.
                let spawned = cx
                    .background_executor()
                    .spawn(async move { TrayHandle::spawn(initial_snapshot) })
                    .await;

                if let Some((tray_handle, cmd_rx)) = spawned {
                    cx.update(|cx| start_tray_tasks(tray_handle, cmd_rx, cx));
                }
            })
            .detach();

            cx.activate(true);
        });
}

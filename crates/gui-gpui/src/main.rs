//! Binary entrypoint for Bayesian SSH v3 (`bayesian-ssh-gpui`).

mod main_tray;
mod single_instance;

use bayesian_ssh_gpui::components::window_chrome::MainWindowCloseHandler;
use bayesian_ssh_gpui::{
    BsshWorkspace, EmbeddedAssets, TrayCommand, TrayHandle, bind_workspace_keys,
    client_window_options, register_embedded_fonts,
};
use gpui::{
    App, AsyncApp, Bounds, QuitMode, Window, WindowId, WindowOptions, prelude::*, px, size,
};
use tracing_subscriber::EnvFilter;

use main_tray::{
    AppTrayState, compute_tray_snapshot, handle_tray_command, quit_application,
    shutdown_tray_handle, start_tray_tasks, sync_tray_snapshot,
};

const APP_ID: &str = "dev.bayesian.ssh.v3";

fn main_window_options(bounds: Bounds<gpui::Pixels>) -> WindowOptions {
    client_window_options(bounds, size(px(960.0), px(620.0)), APP_ID)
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

        ws.update(cx, |ws, cx| {
            ws.set_window_visible(false);
            if notify_once {
                ws.push_toast("Bayesian SSH is running in the system tray");
            }
            cx.notify();
        });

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

    let ws = cx.update_global::<AppTrayState, _>(|state, _| {
        state.main_window = None;
        state.workspace.clone()
    });
    ws.update(cx, |ws, _| {
        ws.set_window_visible(false);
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
                    ws.set_window_visible(true);
                    window.focus(&ws.focus_handle, cx);
                    window.activate_window();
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
pub(crate) fn ensure_main_window_visible(cx: &mut App) {
    let existing = cx
        .try_global::<AppTrayState>()
        .and_then(|state| state.main_window);

    if let Some(handle) = existing {
        let activated = handle
            .update(cx, |ws, window, cx| {
                ws.set_window_visible(true);
                window.activate_window();
                window.focus(&ws.focus_handle, cx);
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

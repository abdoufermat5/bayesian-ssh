//! System tray controller state, snapshot syncing, command dispatch, and shutdown helpers.

use std::collections::{HashMap, HashSet};
use std::pin::pin;
use std::time::Duration;

use bayesian_ssh_gpui::{BsshWorkspace, TrayCommand, TrayHandle, TraySnapshot};
use bssh_gui_core::events::{CoreEvent, WorkspaceMode};
use futures_util::future::select;
use gpui::{
    AnyWindowHandle, App, AsyncApp, Entity, Global, WindowBounds, WindowHandle, prelude::*,
};

use crate::{ensure_main_window_visible, single_instance};

const MAX_TRAY_RECENT_HOSTS: usize = 6;
const TRAY_SNAPSHOT_FALLBACK_INTERVAL: Duration = Duration::from_secs(5);

/// Application-wide system tray & main-window lifecycle state.
pub(crate) struct AppTrayState {
    pub(crate) _instance_guard: Option<single_instance::InstanceGuard>,
    pub(crate) tray: Option<TrayHandle>,
    pub(crate) quitting: bool,
    pub(crate) reopening: bool,
    pub(crate) main_window: Option<WindowHandle<BsshWorkspace>>,
    pub(crate) last_bounds: Option<WindowBounds>,
    pub(crate) workspace: Entity<BsshWorkspace>,
    pub(crate) last_snapshot: TraySnapshot,
    pub(crate) notified_hidden_once: bool,
}

impl Global for AppTrayState {}

pub(crate) fn compute_tray_snapshot(ws: &BsshWorkspace, window_visible: bool) -> TraySnapshot {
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
    let mut fleet_lookup: HashMap<&str, (uuid::Uuid, &str)> =
        HashMap::with_capacity(ws.core.fleet.len().saturating_mul(2));
    for item in &ws.core.fleet {
        fleet_lookup
            .entry(item.name.as_str())
            .or_insert((item.id, item.name.as_str()));
        fleet_lookup
            .entry(item.host_uri.as_str())
            .or_insert((item.id, item.name.as_str()));
    }

    for entry in &ws.core.session_history {
        if recent_hosts.len() >= MAX_TRAY_RECENT_HOSTS {
            break;
        }
        if let Some(&(id, name)) = fleet_lookup.get(entry.host.as_str())
            && seen.insert(id)
        {
            recent_hosts.push((id, name.to_string()));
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
pub(crate) fn sync_tray_snapshot(cx: &mut App) {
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

pub(crate) fn shutdown_tray_handle(cx: &mut App) {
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
pub(crate) fn quit_application(cx: &mut App) {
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

pub(crate) fn handle_tray_command(cmd: TrayCommand, cx: &mut App) {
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

pub(crate) fn start_tray_tasks(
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

    let mut bus_rx = cx
        .try_global::<AppTrayState>()
        .map(|state| state.workspace.read(cx).core.bus.subscribe());

    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            let mut bus_closed = false;
            let should_sync = if let Some(rx) = bus_rx.as_mut() {
                let mut sync_now = false;
                let timer_fut = pin!(
                    cx.background_executor()
                        .timer(TRAY_SNAPSHOT_FALLBACK_INTERVAL)
                );
                let recv_fut = pin!(rx.recv());
                match select(recv_fut, timer_fut).await {
                    futures_util::future::Either::Left((res, _)) => match res {
                        Ok(
                            CoreEvent::SessionExited { .. }
                            | CoreEvent::AiControlUpdated
                            | CoreEvent::ModeChanged(_),
                        )
                        | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                            sync_now = true;
                        }
                        Ok(_) => {}
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                            bus_closed = true;
                        }
                    },
                    futures_util::future::Either::Right(((), _)) => {
                        sync_now = true;
                    }
                }
                sync_now
            } else {
                cx.background_executor()
                    .timer(TRAY_SNAPSHOT_FALLBACK_INTERVAL)
                    .await;
                true
            };
            if bus_closed {
                bus_rx = None;
            }
            if !should_sync {
                continue;
            }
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

//! Async `EventBus` listener, 60fps animation/replay ticker, and live backend polling.

use std::pin::pin;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use bssh_gui_core::events::{CoreEvent, ToastLevel, WorkspaceMode};
use bssh_gui_core::settings_store::Osc52Policy;
use bssh_gui_core::sftp::TransferStatus;
use futures_util::future::select;
use gpui::{ClipboardItem, Context, Task};
use tokio::sync::{Notify, broadcast};
use uuid::Uuid;

use super::BsshWorkspace;
use crate::components::overlays::PendingConfirmAction;

pub(super) fn spawn_event_loop(
    mut rx: broadcast::Receiver<CoreEvent>,
    loop_wake: Arc<AtomicBool>,
    loop_notify: Arc<Notify>,
    cx: &mut Context<BsshWorkspace>,
) -> Task<()> {
    cx.spawn(async move |this, cx| {
        let mut last_event_paint = Instant::now() - Duration::from_secs(1);
        let handle_event = |ev: CoreEvent,
                            needs_repaint: &mut bool,
                            toast_updates: &mut Vec<(ToastLevel, String)>,
                            clipboard_writes: &mut Vec<String>,
                            clipboard_reads: &mut Vec<Uuid>,
                            bell_sessions: &mut Vec<Uuid>| match ev {
            CoreEvent::SessionOutput { .. }
            | CoreEvent::CommandFinished { .. }
            | CoreEvent::ThemeChanged(_)
            | CoreEvent::ModeChanged(_)
            | CoreEvent::PairOpsUpdated
            | CoreEvent::AiControlUpdated
            | CoreEvent::SchedulerUpdated
            | CoreEvent::BroadcastDivergence { .. }
            | CoreEvent::TerminalTitleChanged { .. } => {
                *needs_repaint = true;
            }
            CoreEvent::SessionExited { exit_code, .. } => {
                *needs_repaint = true;
                let (level, msg) = match exit_code {
                    Some(0) => (
                        ToastLevel::Info,
                        "Shell session closed: exited cleanly (0)".to_string(),
                    ),
                    Some(code) => (
                        ToastLevel::Warning,
                        format!("Shell session exited: status {code}"),
                    ),
                    None => (ToastLevel::Warning, "Shell session exited".to_string()),
                };
                toast_updates.push((level, msg));
            }
            CoreEvent::Toast { level, message } => {
                *needs_repaint = true;
                toast_updates.push((level, message));
            }
            CoreEvent::TerminalClipboardWrite { text, .. } => {
                clipboard_writes.push(text);
            }
            CoreEvent::TerminalClipboardReadRequest { session_id } => {
                clipboard_reads.push(session_id);
            }
            CoreEvent::TerminalBell { session_id } => {
                *needs_repaint = true;
                bell_sessions.push(session_id);
            }
        };

        loop {
            let mut needs_repaint = false;
            let mut toast_updates: Vec<(ToastLevel, String)> = Vec::new();
            let mut clipboard_writes: Vec<String> = Vec::new();
            let mut clipboard_reads: Vec<Uuid> = Vec::new();
            let mut bell_sessions: Vec<Uuid> = Vec::new();

            if loop_wake.load(Ordering::Acquire) {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
            } else {
                let notified = loop_notify.notified();
                let mut notified = pin!(notified);
                notified.as_mut().enable();
                if !loop_wake.load(Ordering::Acquire) {
                    let recv_fut = pin!(rx.recv());
                    match select(recv_fut, notified).await {
                        futures_util::future::Either::Left((res, _)) => match res {
                            Ok(ev) => handle_event(
                                ev,
                                &mut needs_repaint,
                                &mut toast_updates,
                                &mut clipboard_writes,
                                &mut clipboard_reads,
                                &mut bell_sessions,
                            ),
                            Err(broadcast::error::RecvError::Lagged(_)) => {
                                needs_repaint = true;
                            }
                            Err(broadcast::error::RecvError::Closed) => return,
                        },
                        futures_util::future::Either::Right(((), _)) => {}
                    }
                    let elapsed = last_event_paint.elapsed();
                    if needs_repaint && elapsed < Duration::from_millis(8) {
                        cx.background_executor()
                            .timer(Duration::from_millis(8) - elapsed)
                            .await;
                    }
                }
            }

            loop {
                match rx.try_recv() {
                    Ok(ev) => handle_event(
                        ev,
                        &mut needs_repaint,
                        &mut toast_updates,
                        &mut clipboard_writes,
                        &mut clipboard_reads,
                        &mut bell_sessions,
                    ),
                    Err(broadcast::error::TryRecvError::Lagged(_)) => {
                        needs_repaint = true;
                    }
                    Err(broadcast::error::TryRecvError::Empty) => break,
                    Err(broadcast::error::TryRecvError::Closed) => return,
                }
            }

            let ui_animating = loop_wake.load(Ordering::Acquire);
            if !needs_repaint
                && toast_updates.is_empty()
                && clipboard_writes.is_empty()
                && clipboard_reads.is_empty()
                && bell_sessions.is_empty()
                && !ui_animating
            {
                if this.upgrade().is_none() {
                    return;
                }
                continue;
            }

            let ok = this
                .update(cx, |ws, cx| {
                    let now = Instant::now();
                    let dt = now
                        .saturating_duration_since(ws.last_tick_at)
                        .as_secs_f64()
                        .clamp(0.0, 0.1);
                    ws.last_tick_at = now;

                    let mut dirty = needs_repaint;

                    // Step asciicast v2 replay playback when playing.
                    if ws.replay_playing {
                        let more = ws.core.replay_player.step(dt);
                        ws.replay_progress = ws.core.replay_player.progress_fraction();
                        if !more {
                            ws.replay_playing = false;
                        }
                        dirty = true;
                    }

                    // Drain completed PQC fleet scans, tunnel statuses, source sync/tests, and Pair Ops peers.
                    if ws.core.poll_background_updates() {
                        dirty = true;
                    }
                    if ws.source_testing && ws.core.last_source_test.is_some() {
                        ws.source_testing = false;
                        dirty = true;
                    }

                    // Detect async SFTP revision bumps without redundant redraws.
                    let sftp_rev = ws.core.remote_sftp.revision();
                    if sftp_rev != ws.last_sftp_rev {
                        ws.last_sftp_rev = sftp_rev;
                        if !ws.sftp_path_focused {
                            let cwd = ws.core.remote_sftp.snapshot().cwd;
                            if !cwd.is_empty() && ws.sftp_path_field.value != cwd {
                                ws.sftp_path_field.set_value(cwd);
                            }
                        }
                        dirty = true;
                    }

                    // Detect live Trust Workbench revision bumps and PQC scan progress changes.
                    let trust_rev = ws.core.trust.revision();
                    if trust_rev != ws.last_trust_rev {
                        ws.last_trust_rev = trust_rev;
                        dirty = true;
                    }
                    let trust_snap = ws.core.trust.snapshot();
                    if trust_snap.scan.running != ws.last_trust_scan_running
                        || trust_snap.scan.completed != ws.last_trust_scan_completed
                    {
                        ws.last_trust_scan_running = trust_snap.scan.running;
                        ws.last_trust_scan_completed = trust_snap.scan.completed;
                        dirty = true;
                    }

                    // Detect Pair Ops relay connection status transitions.
                    let pair_status = ws.core.pair_client.status();
                    if pair_status != ws.last_pair_status {
                        ws.last_pair_status = pair_status;
                        dirty = true;
                    }

                    let synth_state = ws.core.ai_control.synthesis_state();
                    if synth_state.latest_diagnosis != ws.last_diagnosis
                        && synth_state.latest_diagnosis.is_some()
                    {
                        ws.last_diagnosis = synth_state.latest_diagnosis;
                        dirty = true;
                    }
                    if synth_state.synth_revision > ws.ai_synth_applied_rev
                        && let Some(res) = synth_state.latest_synth
                    {
                        ws.ai_sandbox_field.set_value(res.command);
                        ws.ai_synth_applied_rev = synth_state.synth_revision;
                        dirty = true;
                    }

                    for (level, msg) in toast_updates.drain(..) {
                        ws.toasts.push(level, msg);
                        dirty = true;
                    }
                    for text in clipboard_writes.drain(..) {
                        if ws.core.settings.terminal.osc52_policy != Osc52Policy::Off {
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                            ws.toasts.push(
                                ToastLevel::Info,
                                "Remote terminal copied text to clipboard (OSC 52)",
                            );
                            dirty = true;
                        }
                    }
                    for sid in clipboard_reads.drain(..) {
                        if ws.core.settings.terminal.osc52_policy == Osc52Policy::Prompt {
                            let session_title = ws
                                .core
                                .sessions
                                .list_sessions()
                                .into_iter()
                                .find(|s| s.id == sid)
                                .map(|s| s.title)
                                .unwrap_or_else(|| "terminal".to_string());
                            ws.request_confirm(PendingConfirmAction::Osc52ClipboardRead {
                                session_id: sid,
                                session_title,
                            });
                            dirty = true;
                        }
                    }
                    let mut scheduled_bell_clear = false;
                    for sid in bell_sessions.drain(..) {
                        if ws.core.settings.terminal.visual_bell {
                            ws.visual_bell_until
                                .insert(sid, now + Duration::from_millis(180));
                            scheduled_bell_clear = true;
                            dirty = true;
                        }
                    }
                    let before_bells = ws.visual_bell_until.len();
                    ws.visual_bell_until.retain(|_, until| *until > now);
                    if ws.visual_bell_until.len() != before_bells {
                        dirty = true;
                    }
                    if scheduled_bell_clear {
                        cx.spawn(async move |weak, cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(190))
                                .await;
                            let _ = weak.update(cx, |ws, cx| {
                                let now = Instant::now();
                                let before = ws.visual_bell_until.len();
                                ws.visual_bell_until.retain(|_, until| *until > now);
                                if ws.visual_bell_until.len() != before {
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                    }
                    if ws.toasts.tick() {
                        dirty = true;
                    }
                    ws.motion.dock_expand.set_target(
                        if ws.dock_hovered || ws.core.settings.dock_always_expanded {
                            1.0
                        } else {
                            0.0
                        },
                    );
                    if ws.motion.tick(ws.core.effects.reduced_motion) {
                        dirty = true;
                    }

                    let sftp_active = ws.core.mode == WorkspaceMode::Files && {
                        let s = ws.core.remote_sftp.snapshot();
                        s.loading
                            || s.transfers.iter().any(|t| {
                                matches!(
                                    t.status,
                                    TransferStatus::Pending | TransferStatus::Running
                                )
                            })
                    };
                    let still_active = !ws.toasts.is_empty()
                        || !ws.motion.is_idle()
                        || ws.replay_playing
                        || trust_snap.scan.running
                        || sftp_active;
                    ws.animation_wake.store(still_active, Ordering::Release);
                    if dirty {
                        cx.notify();
                    }
                })
                .is_ok();
            if !ok {
                return;
            }
            if needs_repaint {
                last_event_paint = Instant::now();
            }
        }
    })
}

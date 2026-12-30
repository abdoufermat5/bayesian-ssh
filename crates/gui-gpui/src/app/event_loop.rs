//! Async `EventBus` listener, 60fps animation/replay ticker, and live backend polling.

use std::pin::pin;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use bssh_gui_core::events::{CoreEvent, ToastLevel, WorkspaceMode};
use bssh_gui_core::settings_store::Osc52Policy;
use futures_util::future::select;
use gpui::{ClipboardItem, Context, Task};
use tokio::sync::{Notify, broadcast};
use uuid::Uuid;

use super::BsshWorkspace;
use crate::components::overlays::PendingConfirmAction;

pub(super) fn spawn_event_loop(
    mut rx: broadcast::Receiver<CoreEvent>,
    loop_wake: Arc<AtomicBool>,
    loop_slow_wake: Arc<AtomicBool>,
    loop_notify: Arc<Notify>,
    cx: &mut Context<BsshWorkspace>,
) -> Task<()> {
    cx.spawn(async move |this, cx| {
        let mut last_event_paint = Instant::now() - Duration::from_secs(1);
        let mut last_ai_synth_rev = 0u64;
        let mut last_replay_clock_sec: i64 = -1;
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
                    let event_or_notify = select(recv_fut, notified);
                    if loop_slow_wake.load(Ordering::Acquire) {
                        let slow_timer =
                            pin!(cx.background_executor().timer(Duration::from_millis(100)));
                        if let futures_util::future::Either::Left((ev_res, _)) =
                            select(event_or_notify, slow_timer).await
                            && let futures_util::future::Either::Left((res, _)) = ev_res
                        {
                            match res {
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
                            }
                        }
                    } else if let futures_util::future::Either::Left((res, _)) =
                        event_or_notify.await
                    {
                        match res {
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
                        }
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

            let ui_animating =
                loop_wake.load(Ordering::Acquire) || loop_slow_wake.load(Ordering::Acquire);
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
                        let gen_before = ws.core.replay_player.generation();
                        let more = ws.core.replay_player.step(dt);
                        let gen_after = ws.core.replay_player.generation();
                        let clock_sec = ws.core.replay_player.current_time_secs().floor() as i64;
                        ws.replay_progress = ws.core.replay_player.progress_fraction();
                        if !more {
                            ws.replay_playing = false;
                            last_replay_clock_sec = -1;
                            dirty = true;
                        } else if gen_after != gen_before || clock_sec != last_replay_clock_sec {
                            last_replay_clock_sec = clock_sec;
                            dirty = true;
                        }
                    } else {
                        last_replay_clock_sec = -1;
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

                    // Detect live Trust Workbench revision bumps and PQC scan progress changes without cloning on idle ticks.
                    let trust_rev = ws.core.trust.revision();
                    let trust_scan_running = ws.core.trust.is_scan_running();
                    if trust_rev != ws.last_trust_rev
                        || trust_scan_running != ws.last_trust_scan_running
                    {
                        ws.last_trust_rev = trust_rev;
                        ws.last_trust_scan_running = trust_scan_running;
                        ws.last_trust_scan_completed = ws.core.trust.snapshot().scan.completed;
                        dirty = true;
                    }

                    // Detect Pair Ops relay connection status transitions.
                    let pair_status = ws.core.pair_client.status();
                    if pair_status != ws.last_pair_status {
                        ws.last_pair_status = pair_status;
                        dirty = true;
                    }

                    let synth_rev = ws.core.ai_control.synthesis_revision();
                    if synth_rev != last_ai_synth_rev {
                        last_ai_synth_rev = synth_rev;
                        let synth_state = ws.core.ai_control.synthesis_state();
                        if synth_state.latest_diagnosis != ws.last_diagnosis
                            && synth_state.latest_diagnosis.is_some()
                        {
                            ws.last_diagnosis = synth_state.latest_diagnosis;
                            dirty = true;
                        }
                        if synth_state.synth_revision > ws.ai_synth_applied_rev
                            && synth_state.latest_synth.is_some()
                        {
                            ws.ai_synth_applied_rev = synth_state.synth_revision;
                            dirty = true;
                        }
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
                                .session_summary(sid)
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
                    let reduced_motion = ws.core.effects.reduced_motion;
                    if ws.window_visible {
                        if ws.toasts.tick(reduced_motion) {
                            dirty = true;
                        }
                        ws.motion.dock_expand.set_target(
                            if ws.dock_hovered || ws.core.settings.dock_always_expanded {
                                1.0
                            } else {
                                0.0
                            },
                        );
                        if ws.motion.tick(reduced_motion) {
                            dirty = true;
                        }

                        let sftp_active =
                            ws.core.mode == WorkspaceMode::Files && ws.core.remote_sftp.is_active();
                        let fast_active = ws.toasts.needs_fast_animation(reduced_motion)
                            || !ws.motion.is_idle()
                            || ws.replay_playing
                            || trust_scan_running
                            || sftp_active;
                        let slow_active = !fast_active && ws.toasts.has_active_countdown();
                        ws.animation_wake.store(fast_active, Ordering::Release);
                        ws.animation_slow_wake.store(slow_active, Ordering::Release);
                    } else {
                        ws.animation_wake.store(false, Ordering::Release);
                        ws.animation_slow_wake.store(false, Ordering::Release);
                    }
                    if dirty && (ws.window_visible || !ws.detached_windows.is_empty()) {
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

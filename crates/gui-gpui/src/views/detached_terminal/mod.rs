//! Native Detached GPU Terminal Popout Window (Penpot `02.C`).
//!
//! Shares the exact live `SessionManager` PTY with `BsshWorkspace` (zero reconnect or
//! buffer loss), uses client-side Penpot chrome (`WindowDecorations::Client`), and safely
//! reattaches the session back into the main workspace on `Reattach` or window close.
//!
//! Provides full terminal parity with the main workspace: grid-anchored selection,
//! scrollback regex/case-sensitive search, per-window zoom, visual bell, OSC 52 policy,
//! bracketed/multi-line paste confirmation, context menu with keyboard nav, and link opening.

mod actions;
mod confirm;
mod input;
mod render;

use std::pin::pin;
use std::time::{Duration, Instant};

use bssh_gui_core::events::{CoreEvent, EventBus};
use bssh_gui_core::settings_store::{Osc52Policy, TerminalBehaviorConfig};
use bssh_gui_core::terminal::{GridPoint, SessionManager};
use futures_util::future::{Either, select};
use gpui::{App, ClipboardItem, Context, Entity, FocusHandle, Task, WeakEntity, Window};
use uuid::Uuid;

use crate::app::{BsshWorkspace, TermSelection};
use crate::components::overlays::PendingConfirmAction;
use crate::components::terminal_context_menu::TerminalContextMenuState;
use crate::components::terminal_search_bar::TerminalSearchState;

const MIN_FONT_SIZE_PX: f32 = 9.0;
const MAX_FONT_SIZE_PX: f32 = 28.0;
const VISUAL_BELL_DURATION: Duration = Duration::from_millis(160);

/// Independent GPUI popout window hosting one detached live terminal session.
pub struct DetachedTerminalWindow {
    pub session_id: Uuid,
    pub sessions: SessionManager,
    pub parent: WeakEntity<BsshWorkspace>,
    pub focus_handle: FocusHandle,
    pub pinned: bool,
    pub term_selection: Option<TermSelection>,
    pub selecting_terminal: Option<(Uuid, GridPoint)>,
    pub term_search: TerminalSearchState,
    pub zoom_font_size: Option<f32>,
    pub context_menu: Option<TerminalContextMenuState>,
    pub pending_confirm: Option<PendingConfirmAction>,
    pub pending_osc52_read: bool,
    pub hovered_link: Option<String>,
    pub visual_bell_until: Option<Instant>,
    pub(super) reattached: bool,
    _event_loop_task: Task<()>,
}

impl DetachedTerminalWindow {
    /// Creates a detached GPU popout window bound to an active `SessionManager` session.
    pub fn new(
        session_id: Uuid,
        sessions: SessionManager,
        bus: EventBus,
        parent: Entity<BsshWorkspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut rx = bus.subscribe();
        let parent_weak = parent.downgrade();
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let _event_loop_task = cx.spawn(async move |this, cx| {
            let mut last_paint = Instant::now() - Duration::from_secs(1);
            let mut bell_deadline: Option<Instant> = None;

            let is_relevant = |ev: &CoreEvent| match ev {
                CoreEvent::SessionOutput {
                    session_id: sid, ..
                }
                | CoreEvent::CommandFinished {
                    session_id: sid, ..
                }
                | CoreEvent::SessionExited {
                    session_id: sid, ..
                }
                | CoreEvent::TerminalClipboardWrite {
                    session_id: sid, ..
                }
                | CoreEvent::TerminalClipboardReadRequest { session_id: sid }
                | CoreEvent::TerminalTitleChanged {
                    session_id: sid, ..
                }
                | CoreEvent::TerminalBell { session_id: sid } => *sid == session_id,
                CoreEvent::ThemeChanged(_) => true,
                _ => false,
            };

            loop {
                let mut pending_events: Vec<CoreEvent> = Vec::new();
                let mut clear_expired_bell = false;

                let mut needs_repaint = if let Some(deadline) = bell_deadline {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        bell_deadline = None;
                        clear_expired_bell = true;
                        true
                    } else {
                        let recv_fut = pin!(rx.recv());
                        let timer_fut = pin!(cx.background_executor().timer(remaining));
                        match select(recv_fut, timer_fut).await {
                            Either::Left((res, _)) => match res {
                                Ok(ev) => {
                                    let rel = is_relevant(&ev);
                                    if rel {
                                        pending_events.push(ev);
                                    }
                                    rel
                                }
                                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => true,
                                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                            },
                            Either::Right(((), _)) => {
                                bell_deadline = None;
                                clear_expired_bell = true;
                                true
                            }
                        }
                    }
                } else {
                    match rx.recv().await {
                        Ok(ev) => {
                            let rel = is_relevant(&ev);
                            if rel {
                                pending_events.push(ev);
                            }
                            rel
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => true,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                    }
                };
                if needs_repaint && !clear_expired_bell {
                    let elapsed = last_paint.elapsed();
                    if elapsed < Duration::from_millis(8) {
                        cx.background_executor()
                            .timer(Duration::from_millis(8) - elapsed)
                            .await;
                    }
                }
                loop {
                    match rx.try_recv() {
                        Ok(ev) => {
                            if is_relevant(&ev) {
                                needs_repaint = true;
                                pending_events.push(ev);
                            }
                        }
                        Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => {
                            needs_repaint = true;
                        }
                        Err(tokio::sync::broadcast::error::TryRecvError::Empty) => break,
                        Err(tokio::sync::broadcast::error::TryRecvError::Closed) => return,
                    }
                }
                if needs_repaint {
                    let ok = this
                        .update(cx, |win, cx| {
                            if clear_expired_bell
                                && win
                                    .visual_bell_until
                                    .is_some_and(|until| Instant::now() >= until)
                            {
                                win.visual_bell_until = None;
                            }
                            let behavior = win.terminal_behavior(cx);
                            for ev in pending_events {
                                match ev {
                                    CoreEvent::TerminalClipboardWrite {
                                        session_id: sid,
                                        text,
                                    } if sid == session_id => {
                                        if !matches!(behavior.osc52_policy, Osc52Policy::Off) {
                                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                                        }
                                    }
                                    CoreEvent::TerminalClipboardReadRequest { session_id: sid }
                                        if sid == session_id =>
                                    {
                                        if matches!(behavior.osc52_policy, Osc52Policy::Prompt) {
                                            win.pending_osc52_read = true;
                                        }
                                    }
                                    CoreEvent::TerminalTitleChanged {
                                        session_id: sid, ..
                                    } if sid == session_id => {}
                                    CoreEvent::TerminalBell { session_id: sid }
                                        if sid == session_id && behavior.visual_bell =>
                                    {
                                        let until = Instant::now() + VISUAL_BELL_DURATION;
                                        win.visual_bell_until = Some(until);
                                        bell_deadline = Some(until);
                                    }
                                    _ => {}
                                }
                            }
                            cx.notify();
                        })
                        .is_ok();
                    if !ok {
                        return;
                    }
                    last_paint = Instant::now();
                } else if this.upgrade().is_none() {
                    return;
                }
            }
        });

        // When the detached OS window closes for any reason, automatically return the session
        // back to the main workspace so the user's running SSH/shell session is never orphaned.
        let sid_on_close = session_id;
        let parent_on_close = parent_weak.clone();
        cx.on_release(move |win: &mut Self, cx| {
            if !win.reattached
                && let Some(parent_entity) = parent_on_close.upgrade()
            {
                parent_entity.update(cx, |ws, cx| {
                    ws.on_detached_window_closed(sid_on_close);
                    cx.notify();
                });
            }
        })
        .detach();

        Self {
            session_id,
            sessions,
            parent: parent_weak,
            focus_handle,
            pinned: false,
            term_selection: None,
            selecting_terminal: None,
            term_search: TerminalSearchState::default(),
            zoom_font_size: None,
            context_menu: None,
            pending_confirm: None,
            pending_osc52_read: false,
            hovered_link: None,
            visual_bell_until: None,
            reattached: false,
            _event_loop_task,
        }
    }

    /// Returns the effective terminal behavior preferences inherited from the main workspace.
    pub fn terminal_behavior(&self, cx: &App) -> TerminalBehaviorConfig {
        self.parent
            .upgrade()
            .map(|p| p.read(cx).core.settings.terminal.clone())
            .unwrap_or_default()
    }
}

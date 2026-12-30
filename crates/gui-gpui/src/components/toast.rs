//! Quiet-luxury floating in-app notification stack (`ToastStack`) for Bayesian SSH v3.
//!
//! Features:
//! - Anchored cleanly at bottom-right above the dock clearance (never blocking top-bar or card headers)
//! - Semantic severity styling (`Success`, `Info`, `Warning`, `Error`) aligned to `PaletteTokens`
//! - Automatic structured title/detail parsing for crisp scannability
//! - Smooth auto-dismiss TTL with hover-to-pause and a razor-thin 2px countdown bar
//! - Max 3 stacked cards with deduplication and explicit `×` dismiss buttons.

use std::time::{Duration, Instant};

use bssh_gui_core::events::ToastLevel;
use gpui::{AnyElement, Context, FontWeight, Rgba, div, prelude::*, px, relative};

use crate::app::BsshWorkspace;
use crate::components::motion::{ease_out_cubic, lerp};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, shadow_island};

/// Maximum number of notifications visible simultaneously.
const MAX_VISIBLE_TOASTS: usize = 3;

/// Cadence for steady-state toast countdown bar repaints (~10Hz instead of 60Hz).
const TOAST_PROGRESS_STEP: Duration = Duration::from_millis(100);
const TOAST_ENTER_MS: u128 = 220;
const TOAST_EXIT_MS: u128 = 250;

/// Default auto-dismiss durations per severity level.
fn ttl_for_level(level: ToastLevel) -> Duration {
    match level {
        ToastLevel::Info | ToastLevel::Success => Duration::from_millis(3600),
        ToastLevel::Warning => Duration::from_millis(5000),
        ToastLevel::Error => Duration::from_millis(6500),
    }
}

/// A single active in-app notification item.
#[derive(Clone, Debug)]
pub struct ToastItem {
    pub id: u64,
    pub level: ToastLevel,
    pub title: String,
    pub detail: Option<String>,
    pub duration: Duration,
    pub elapsed: Duration,
    pub hovered: bool,
}

impl ToastItem {
    /// Returns the remaining fraction (`0.0..=1.0`) before auto-dismiss.
    pub fn remaining_fraction(&self) -> f32 {
        let total = self.duration.as_secs_f32().max(0.001);
        (1.0 - self.elapsed.as_secs_f32() / total).clamp(0.0, 1.0)
    }

    /// Returns `(opacity, slide_offset_px)` for smooth entrance & exit motion.
    pub fn visual_motion(&self, reduced_motion: bool) -> (f32, f32) {
        if reduced_motion {
            return (1.0, 0.0);
        }
        let elapsed_ms = self.elapsed.as_secs_f32() * 1000.0;
        let remain_ms = self.duration.saturating_sub(self.elapsed).as_secs_f32() * 1000.0;

        let enter_t = ease_out_cubic((elapsed_ms / 210.0).clamp(0.0, 1.0));
        let exit_t = if self.hovered {
            1.0
        } else {
            ease_out_cubic((remain_ms / 240.0).clamp(0.0, 1.0))
        };

        let opacity = (enter_t * exit_t).clamp(0.0, 1.0);
        let offset_y = lerp(10.0, 0.0, enter_t) + lerp(6.0, 0.0, exit_t);
        (opacity, offset_y)
    }

    /// Returns `true` when this toast is actively sliding/fading in or out.
    pub fn is_transitioning(&self, reduced_motion: bool) -> bool {
        if reduced_motion || self.hovered {
            return false;
        }
        let elapsed_ms = self.elapsed.as_millis();
        let remain_ms = self.duration.saturating_sub(self.elapsed).as_millis();
        elapsed_ms < TOAST_ENTER_MS || remain_ms < TOAST_EXIT_MS
    }

    /// Returns `true` when the toast has expired and is not currently hovered.
    pub fn is_expired(&self) -> bool {
        !self.hovered && self.elapsed >= self.duration
    }
}

/// Manages the bounded queue of active in-app notifications and their auto-dismiss clock.
#[derive(Debug)]
pub struct ToastStack {
    next_id: u64,
    items: Vec<ToastItem>,
    last_tick: Instant,
    since_last_paint: Duration,
}

impl Default for ToastStack {
    fn default() -> Self {
        Self::new()
    }
}

impl ToastStack {
    /// Creates an empty notification stack.
    pub fn new() -> Self {
        Self {
            next_id: 1,
            items: Vec::new(),
            last_tick: Instant::now(),
            since_last_paint: Duration::ZERO,
        }
    }

    /// Returns `true` when at least one toast is currently visible.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Returns all currently visible toasts in display order (oldest first, newest at bottom).
    pub fn items(&self) -> &[ToastItem] {
        &self.items
    }

    /// Pushes a notification with an explicit severity level, auto-splitting `"Title: detail"`.
    pub fn push(&mut self, level: ToastLevel, raw_message: impl Into<String>) {
        let raw = raw_message.into();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        let (title, detail) = split_title_detail(trimmed);
        self.push_structured(level, title, detail);
    }

    /// Pushes a structured notification with explicit title and optional secondary detail line.
    pub fn push_structured(
        &mut self,
        level: ToastLevel,
        title: impl Into<String>,
        detail: Option<String>,
    ) {
        let title = title.into();
        let detail = detail.and_then(|d| {
            let t = d.trim();
            (!t.is_empty()).then(|| t.to_string())
        });

        // Deduplicate identical active notifications by refreshing their timer instead of stacking duplicates.
        if let Some(existing) = self
            .items
            .iter_mut()
            .find(|item| item.level == level && item.title == title && item.detail == detail)
        {
            existing.elapsed = Duration::ZERO;
            existing.duration = ttl_for_level(level);
            self.last_tick = Instant::now();
            self.since_last_paint = Duration::ZERO;
            return;
        }

        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        self.items.push(ToastItem {
            id,
            level,
            title,
            detail,
            duration: ttl_for_level(level),
            elapsed: Duration::ZERO,
            hovered: false,
        });

        while self.items.len() > MAX_VISIBLE_TOASTS {
            self.items.remove(0);
        }
        self.last_tick = Instant::now();
        self.since_last_paint = Duration::ZERO;
    }

    /// Infers severity from a legacy string message and pushes it cleanly.
    pub fn push_inferred(&mut self, message: impl Into<String>) {
        let msg = message.into();
        let level = infer_toast_level(&msg);
        self.push(level, msg);
    }

    /// Returns `true` when any active toast is non-hovered and requires periodic ticking.
    pub fn has_active_countdown(&self) -> bool {
        self.items.iter().any(|item| !item.hovered)
    }

    /// Returns `true` when any active toast needs 60fps enter/exit animation frames.
    pub fn needs_fast_animation(&self, reduced_motion: bool) -> bool {
        self.items
            .iter()
            .any(|item| item.is_transitioning(reduced_motion))
    }

    /// Resets the internal tick baseline without advancing timers (used when waking from hidden).
    pub fn reset_tick_clock(&mut self) {
        self.last_tick = Instant::now();
    }

    /// Advances non-hovered toast timers and removes expired items.
    ///
    /// Returns `true` only when a toast enters/exits, expires, or the throttled
    /// countdown progress interval (~100ms) elapses.
    pub fn tick(&mut self, reduced_motion: bool) -> bool {
        let now = Instant::now();
        let dt = now.saturating_duration_since(self.last_tick);
        self.last_tick = now;

        if self.items.is_empty() {
            self.since_last_paint = Duration::ZERO;
            return false;
        }

        let mut any_progressed = false;
        let mut any_transitioning = false;
        for item in &mut self.items {
            if !item.hovered {
                item.elapsed = item.elapsed.saturating_add(dt);
                any_progressed = true;
                if item.is_transitioning(reduced_motion) {
                    any_transitioning = true;
                }
            }
        }
        let before = self.items.len();
        self.items.retain(|item| !item.is_expired());
        let expired = self.items.len() != before;

        if !any_progressed && !expired {
            return false;
        }

        self.since_last_paint = self.since_last_paint.saturating_add(dt);
        if expired || any_transitioning || self.since_last_paint >= TOAST_PROGRESS_STEP {
            self.since_last_paint = Duration::ZERO;
            true
        } else {
            false
        }
    }

    /// Sets the hover-pause flag for a specific toast by ID.
    pub fn set_hovered(&mut self, id: u64, hovered: bool) {
        if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
            item.hovered = hovered;
        }
    }

    /// Dismisses a single toast by ID.
    pub fn dismiss(&mut self, id: u64) {
        self.items.retain(|item| item.id != id);
    }

    /// Dismisses all active toasts.
    pub fn clear(&mut self) {
        self.items.clear();
    }
}

/// Renders the floating bottom-right notification stack (returns `None` when empty).
pub fn render_toast_stack(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> Option<AnyElement> {
    if ws.toasts.is_empty() {
        return None;
    }

    let bottom_offset = if ws.core.settings.dock_always_expanded {
        82.0
    } else {
        46.0
    };

    let mut stack = div()
        .id("workspace-toast-stack")
        .absolute()
        .bottom(px(bottom_offset))
        .right(px(20.0))
        .flex()
        .flex_col()
        .items_end()
        .gap(px(8.0));

    for item in ws.toasts.items() {
        stack = stack.child(render_toast_card(
            item,
            ws.core.effects.reduced_motion,
            tokens,
            cx,
        ));
    }

    Some(stack.into_any_element())
}

fn render_toast_card(
    item: &ToastItem,
    reduced_motion: bool,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let id = item.id;
    let (accent, icon_name) = toast_style(item.level, tokens);
    let hover_wash = tokens.hover_wash();
    let remaining = item.remaining_fraction();
    let (opacity, offset_y) = item.visual_motion(reduced_motion);
    let card_bg = if tokens.is_light() {
        tokens.dock_bg()
    } else {
        tokens.tint(tokens.bg_elevated, 0.96)
    };
    let border_col = match item.level {
        ToastLevel::Error | ToastLevel::Warning => tokens.tint(accent, 0.38),
        ToastLevel::Success | ToastLevel::Info => tokens.dock_border(),
    };

    let mut text_col = div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .min_w_0()
        .flex_1()
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tokens.text_primary)
                .child(item.title.clone()),
        );

    if let Some(ref detail) = item.detail {
        text_col = text_col.child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .text_color(tokens.text_secondary)
                .child(detail.clone()),
        );
    }

    div()
        .id(("workspace-toast", id as usize))
        .occlude()
        .w(px(336.0))
        .max_w(px(360.0))
        .mt(px(offset_y))
        .opacity(opacity)
        .flex()
        .flex_col()
        .rounded(px(14.0))
        .bg(card_bg)
        .border_1()
        .border_color(border_col)
        .shadow(shadow_island())
        .overflow_hidden()
        .on_hover(cx.listener(move |this, hovered: &bool, _window, cx| {
            this.toasts.set_hovered(id, *hovered);
            if !*hovered {
                this.wake_animations();
            }
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(10.0))
                .px(px(12.0))
                .py(px(10.5))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(24.0))
                        .h(px(24.0))
                        .mt(px(1.0))
                        .rounded(px(8.0))
                        .bg(tokens.tint(accent, 0.14))
                        .border_1()
                        .border_color(tokens.tint(accent, 0.34))
                        .flex_shrink_0()
                        .child(icon(icon_name, 13.0, accent)),
                )
                .child(text_col)
                .child(
                    div()
                        .id(("workspace-toast-close", id as usize))
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(22.0))
                        .h(px(22.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .flex_shrink_0()
                        .hover(move |s| s.bg(hover_wash))
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            this.toasts.dismiss(id);
                            cx.notify();
                        }))
                        .child(icon("x", 12.0, tokens.text_muted)),
                ),
        )
        // Subtle 2px auto-dismiss timer bar along bottom edge (pauses cleanly on hover).
        .child(
            div()
                .w_full()
                .h(px(2.0))
                .bg(tokens.tint(tokens.text_primary, 0.05))
                .child(div().h_full().w(relative(remaining)).bg(if item.hovered {
                    tokens.tint(accent, 0.45)
                } else {
                    tokens.tint(accent, 0.78)
                })),
        )
        .into_any_element()
}

fn toast_style(level: ToastLevel, tokens: &PaletteTokens) -> (Rgba, &'static str) {
    match level {
        ToastLevel::Success => (tokens.status_ok, "check"),
        ToastLevel::Info => (tokens.accent_sage, "terminal"),
        ToastLevel::Warning => (tokens.ai_amber, "alert"),
        ToastLevel::Error => (tokens.status_err, "alert"),
    }
}

#[path = "toast_format.rs"]
mod format;
use self::format::{infer_toast_level, split_title_detail};

#[cfg(test)]
#[path = "toast_tests.rs"]
mod tests;

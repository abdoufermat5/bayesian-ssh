//! Right-click terminal context menu state, grouped action entries, keyboard navigation,
//! and sculpted floating GPUI renderer clamped inside the active viewport.

use gpui::{
    AnyElement, App, FontWeight, MouseButton, MouseDownEvent, Pixels, Point, Size, Window, div,
    prelude::*, px,
};
use uuid::Uuid;

use crate::theme_bridge::{FONT_MONO, FONT_UI, PaletteTokens, icon, shadow_island};

const MENU_WIDTH_PX: f32 = 248.0;
const MENU_MARGIN_PX: f32 = 12.0;
const MENU_ROW_HEIGHT_PX: f32 = 30.0;
const MENU_DIVIDER_HEIGHT_PX: f32 = 9.0;
const MENU_VERTICAL_PADDING_PX: f32 = 10.0;

/// Actions dispatched by the terminal right-click context menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalMenuAction {
    OpenLink(String),
    CopyLink(String),
    Copy,
    Paste,
    SelectAll,
    Find,
    ClearScrollback,
    ResetZoom,
    SplitRight,
    SplitDown,
    TogglePopOut,
    ExplainWithAi,
    SaveAsSnippet,
    BroadcastToFleet,
}

/// Interactive state for an open terminal context menu instance.
#[derive(Debug, Clone)]
pub struct TerminalContextMenuState {
    pub session_id: Uuid,
    pub position: Point<Pixels>,
    pub link_url: Option<String>,
    pub has_selection: bool,
    pub is_zoomed: bool,
    pub is_popped_out: bool,
    /// `true` in Focus mode where split panes are supported; `false` in detached windows.
    pub allow_splits: bool,
    pub selected_index: usize,
}

/// Single rendered row descriptor returned by [`TerminalContextMenuState::entries`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuEntry {
    pub action: TerminalMenuAction,
    pub label: &'static str,
    pub shortcut: Option<&'static str>,
    pub icon_name: &'static str,
    pub enabled: bool,
    pub group: u8,
}

impl TerminalContextMenuState {
    /// Builds the ordered, grouped list of context menu entries reflecting current pane state.
    #[must_use]
    pub fn entries(&self) -> Vec<MenuEntry> {
        let mut items = Vec::with_capacity(14);

        if let Some(url) = self.link_url.as_ref() {
            items.push(MenuEntry {
                action: TerminalMenuAction::OpenLink(url.clone()),
                label: "Open Link",
                shortcut: Some("Ctrl+Click"),
                icon_name: "external-link",
                enabled: true,
                group: 0,
            });
            items.push(MenuEntry {
                action: TerminalMenuAction::CopyLink(url.clone()),
                label: "Copy Link",
                shortcut: None,
                icon_name: "copy",
                enabled: true,
                group: 0,
            });
        }

        // Group 1: Clipboard & selection.
        items.push(MenuEntry {
            action: TerminalMenuAction::Copy,
            label: "Copy",
            shortcut: Some("Ctrl+Shift+C"),
            icon_name: "copy",
            enabled: self.has_selection,
            group: 1,
        });
        items.push(MenuEntry {
            action: TerminalMenuAction::Paste,
            label: "Paste",
            shortcut: Some("Ctrl+Shift+V"),
            icon_name: "download",
            enabled: true,
            group: 1,
        });
        items.push(MenuEntry {
            action: TerminalMenuAction::SelectAll,
            label: "Select All",
            shortcut: Some("Ctrl+Shift+A"),
            icon_name: "check",
            enabled: true,
            group: 1,
        });

        // Group 2: Buffer search, scrollback, and zoom.
        items.push(MenuEntry {
            action: TerminalMenuAction::Find,
            label: "Find...",
            shortcut: Some("Ctrl+Shift+F"),
            icon_name: "search",
            enabled: true,
            group: 2,
        });
        items.push(MenuEntry {
            action: TerminalMenuAction::ClearScrollback,
            label: "Clear Scrollback",
            shortcut: Some("Ctrl+Shift+K"),
            icon_name: "trash",
            enabled: true,
            group: 2,
        });
        items.push(MenuEntry {
            action: TerminalMenuAction::ResetZoom,
            label: "Reset Zoom",
            shortcut: Some("Ctrl+0"),
            icon_name: "refresh",
            enabled: self.is_zoomed,
            group: 2,
        });

        // Group 3: Pane layout and windowing.
        if self.allow_splits {
            items.push(MenuEntry {
                action: TerminalMenuAction::SplitRight,
                label: "Split Right",
                shortcut: None,
                icon_name: "columns",
                enabled: true,
                group: 3,
            });
            items.push(MenuEntry {
                action: TerminalMenuAction::SplitDown,
                label: "Split Down",
                shortcut: None,
                icon_name: "sidebar",
                enabled: true,
                group: 3,
            });
        }
        let (pop_label, pop_icon) = if self.is_popped_out {
            ("Reattach Window", "dock-in")
        } else {
            ("Pop Out Window", "external-link")
        };
        items.push(MenuEntry {
            action: TerminalMenuAction::TogglePopOut,
            label: pop_label,
            shortcut: None,
            icon_name: pop_icon,
            enabled: true,
            group: 3,
        });

        // Group 4: Selection-scoped workflows.
        items.push(MenuEntry {
            action: TerminalMenuAction::ExplainWithAi,
            label: "Explain Selection with AI",
            shortcut: None,
            icon_name: "zap",
            enabled: self.has_selection,
            group: 4,
        });
        items.push(MenuEntry {
            action: TerminalMenuAction::SaveAsSnippet,
            label: "Save Selection as Snippet",
            shortcut: None,
            icon_name: "file",
            enabled: self.has_selection,
            group: 4,
        });
        items.push(MenuEntry {
            action: TerminalMenuAction::BroadcastToFleet,
            label: "Broadcast Selection to Fleet",
            shortcut: None,
            icon_name: "radio",
            enabled: self.has_selection,
            group: 4,
        });

        items
    }

    /// Moves keyboard highlight by `delta` steps, wrapping around and skipping disabled items.
    pub fn move_selection(&mut self, delta: isize) {
        if delta == 0 {
            return;
        }
        let entries = self.entries();
        let len = entries.len();
        if len == 0 || !entries.iter().any(|entry| entry.enabled) {
            return;
        }

        let step: isize = if delta > 0 { 1 } else { -1 };
        let steps = delta.unsigned_abs();
        let mut idx = self.selected_index.min(len - 1);

        for _ in 0..steps {
            for _ in 0..len {
                idx = (idx as isize + step).rem_euclid(len as isize) as usize;
                if entries[idx].enabled {
                    break;
                }
            }
        }
        self.selected_index = idx;
    }

    /// Returns the currently highlighted action if it points to an enabled entry.
    #[must_use]
    pub fn selected_action(&self) -> Option<TerminalMenuAction> {
        let entries = self.entries();
        entries
            .get(self.selected_index)
            .filter(|entry| entry.enabled)
            .map(|entry| entry.action.clone())
    }
}

/// Renders the floating terminal context menu over a full-window dismiss backdrop.
pub fn render_terminal_context_menu(
    state: &TerminalContextMenuState,
    viewport_size: Size<Pixels>,
    tokens: &PaletteTokens,
    on_action: impl Fn(TerminalMenuAction, &mut Window, &mut App) + Clone + 'static,
    on_dismiss: impl Fn(&mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let entries = state.entries();
    let estimated_height = estimate_menu_height(&entries);
    let (left, top) = clamp_menu_origin(
        state.position,
        MENU_WIDTH_PX,
        estimated_height,
        viewport_size,
    );

    let hover_wash = tokens.hover_wash();
    let active_bg = tokens.dock_active_bg();
    let active_border = tokens.tint(tokens.accent_sage, 0.28);
    let transparent_border = tokens.tint(tokens.border_subtle, 0.0);
    let disabled_fg = tokens.tint(tokens.text_muted, 0.55);

    let mut menu = div()
        .id("terminal-context-menu")
        .occlude()
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(px(MENU_WIDTH_PX))
        .py(px(5.0))
        .px(px(5.0))
        .flex()
        .flex_col()
        .rounded(px(12.0))
        .bg(tokens.dock_bg())
        .border_1()
        .border_color(tokens.dock_border())
        .shadow(shadow_island())
        .font_family(FONT_UI)
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_ev: &MouseDownEvent, _window, cx| {
            cx.stop_propagation();
        })
        .on_mouse_down(MouseButton::Right, |_ev: &MouseDownEvent, _window, cx| {
            cx.stop_propagation();
        });

    let mut prev_group: Option<u8> = None;
    for (idx, entry) in entries.into_iter().enumerate() {
        if let Some(group) = prev_group
            && group != entry.group
        {
            menu = menu.child(
                div()
                    .h(px(1.0))
                    .mx(px(6.0))
                    .my(px(4.0))
                    .bg(tokens.border_subtle),
            );
        }
        prev_group = Some(entry.group);

        let is_selected = entry.enabled && idx == state.selected_index;
        let (label_color, icon_color, shortcut_color) = if !entry.enabled {
            (disabled_fg, disabled_fg, disabled_fg)
        } else if is_selected {
            (
                tokens.text_primary,
                tokens.accent_sage,
                tokens.text_secondary,
            )
        } else {
            (
                tokens.text_primary,
                tokens.text_secondary,
                tokens.text_muted,
            )
        };

        let row_left = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .flex_1()
            .min_w_0()
            .child(icon(entry.icon_name, 13.5, icon_color))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(label_color)
                    .truncate()
                    .child(entry.label),
            );

        let row_base = div()
            .id(("terminal-ctx-item", idx))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .h(px(MENU_ROW_HEIGHT_PX))
            .px(px(8.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(if is_selected {
                active_border
            } else {
                transparent_border
            })
            .when(is_selected, |el| el.bg(active_bg))
            .child(row_left)
            .when_some(entry.shortcut, |el, shortcut| {
                el.child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(shortcut_color)
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child(shortcut),
                )
            });

        let row = if entry.enabled {
            let action = entry.action;
            let on_click_action = on_action.clone();
            row_base
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(move |_ev, window, cx| {
                    cx.stop_propagation();
                    on_click_action(action.clone(), window, cx);
                })
        } else {
            row_base.cursor_default()
        };

        menu = menu.child(row);
    }

    let dismiss_left = on_dismiss.clone();
    let dismiss_right = on_dismiss;

    div()
        .id("terminal-context-menu-backdrop")
        .occlude()
        .absolute()
        .inset_0()
        .on_mouse_down(
            MouseButton::Left,
            move |_ev: &MouseDownEvent, window, cx| {
                dismiss_left(window, cx);
            },
        )
        .on_mouse_down(
            MouseButton::Right,
            move |_ev: &MouseDownEvent, window, cx| {
                dismiss_right(window, cx);
            },
        )
        .child(menu)
        .into_any_element()
}

fn estimate_menu_height(entries: &[MenuEntry]) -> f32 {
    let mut dividers = 0usize;
    let mut prev_group: Option<u8> = None;
    for entry in entries {
        if let Some(group) = prev_group
            && group != entry.group
        {
            dividers += 1;
        }
        prev_group = Some(entry.group);
    }
    MENU_VERTICAL_PADDING_PX
        + entries.len() as f32 * MENU_ROW_HEIGHT_PX
        + dividers as f32 * MENU_DIVIDER_HEIGHT_PX
}

fn clamp_menu_origin(
    requested: Point<Pixels>,
    menu_width: f32,
    menu_height: f32,
    viewport_size: Size<Pixels>,
) -> (f32, f32) {
    let max_x = (viewport_size.width.as_f32() - menu_width - MENU_MARGIN_PX).max(MENU_MARGIN_PX);
    let max_y = (viewport_size.height.as_f32() - menu_height - MENU_MARGIN_PX).max(MENU_MARGIN_PX);
    let x = requested.x.as_f32().clamp(MENU_MARGIN_PX, max_x);
    let y = requested.y.as_f32().clamp(MENU_MARGIN_PX, max_y);
    (x, y)
}

#[cfg(test)]
mod tests {
    use gpui::{point, size};

    use super::*;

    fn base_state() -> TerminalContextMenuState {
        TerminalContextMenuState {
            session_id: Uuid::nil(),
            position: point(px(120.0), px(80.0)),
            link_url: None,
            has_selection: false,
            is_zoomed: false,
            is_popped_out: false,
            allow_splits: true,
            selected_index: 0,
        }
    }

    #[test]
    fn entries_include_link_group_only_when_url_present() {
        let without_link = base_state();
        assert!(!without_link.entries().iter().any(|e| e.group == 0));

        let mut with_link = base_state();
        with_link.link_url = Some("https://example.com".to_owned());
        let entries = with_link.entries();
        let group0: Vec<_> = entries.iter().filter(|e| e.group == 0).collect();
        assert_eq!(group0.len(), 2);
        assert_eq!(
            group0[0].action,
            TerminalMenuAction::OpenLink("https://example.com".to_owned())
        );
        assert_eq!(group0[0].shortcut, Some("Ctrl+Click"));
        assert_eq!(
            group0[1].action,
            TerminalMenuAction::CopyLink("https://example.com".to_owned())
        );
    }

    #[test]
    fn entries_gate_selection_zoom_and_split_actions() {
        let mut state = base_state();
        let entries = state.entries();

        let is_enabled = |entries: &[MenuEntry], action: TerminalMenuAction| -> Option<bool> {
            entries
                .iter()
                .find(|entry| entry.action == action)
                .map(|entry| entry.enabled)
        };

        assert_eq!(is_enabled(&entries, TerminalMenuAction::Copy), Some(false));
        assert_eq!(is_enabled(&entries, TerminalMenuAction::Paste), Some(true));
        assert_eq!(
            is_enabled(&entries, TerminalMenuAction::ResetZoom),
            Some(false)
        );
        assert_eq!(
            is_enabled(&entries, TerminalMenuAction::SplitRight),
            Some(true)
        );
        assert_eq!(
            is_enabled(&entries, TerminalMenuAction::ExplainWithAi),
            Some(false)
        );
        assert_eq!(
            is_enabled(&entries, TerminalMenuAction::SaveAsSnippet),
            Some(false)
        );
        assert_eq!(
            is_enabled(&entries, TerminalMenuAction::BroadcastToFleet),
            Some(false)
        );
        assert_eq!(
            entries
                .iter()
                .find(|entry| entry.action == TerminalMenuAction::TogglePopOut)
                .map(|entry| entry.label),
            Some("Pop Out Window")
        );

        state.has_selection = true;
        state.is_zoomed = true;
        state.is_popped_out = true;
        state.allow_splits = false;
        let updated = state.entries();

        assert_eq!(is_enabled(&updated, TerminalMenuAction::Copy), Some(true));
        assert_eq!(
            is_enabled(&updated, TerminalMenuAction::ResetZoom),
            Some(true)
        );
        assert_eq!(is_enabled(&updated, TerminalMenuAction::SplitRight), None);
        assert_eq!(is_enabled(&updated, TerminalMenuAction::SplitDown), None);
        assert_eq!(
            is_enabled(&updated, TerminalMenuAction::ExplainWithAi),
            Some(true)
        );
        assert_eq!(
            is_enabled(&updated, TerminalMenuAction::SaveAsSnippet),
            Some(true)
        );
        assert_eq!(
            is_enabled(&updated, TerminalMenuAction::BroadcastToFleet),
            Some(true)
        );
        assert_eq!(
            updated
                .iter()
                .find(|entry| entry.action == TerminalMenuAction::TogglePopOut)
                .map(|entry| entry.label),
            Some("Reattach Window")
        );
    }

    #[test]
    fn move_selection_skips_disabled_entries_and_wraps() {
        let mut state = base_state();
        // Index 0 is Copy (disabled), index 1 is Paste (enabled).
        assert_eq!(state.selected_action(), None);

        state.move_selection(1);
        assert_eq!(state.selected_action(), Some(TerminalMenuAction::Paste));

        // Stepping backwards wraps past disabled Copy and selection-only group 4 items.
        state.move_selection(-1);
        assert_eq!(
            state.selected_action(),
            Some(TerminalMenuAction::TogglePopOut)
        );

        // Forward from TogglePopOut skips disabled Explain/Save/Broadcast and Copy, landing on Paste.
        state.move_selection(1);
        assert_eq!(state.selected_action(), Some(TerminalMenuAction::Paste));
    }

    #[test]
    fn clamp_menu_origin_keeps_card_inside_viewport() {
        let viewport = size(px(800.0), px(600.0));
        let (x, y) = clamp_menu_origin(point(px(790.0), px(590.0)), 248.0, 320.0, viewport);
        assert_eq!(x, 800.0 - 248.0 - MENU_MARGIN_PX);
        assert_eq!(y, 600.0 - 320.0 - MENU_MARGIN_PX);

        let (min_x, min_y) = clamp_menu_origin(point(px(0.0), px(-5.0)), 248.0, 320.0, viewport);
        assert_eq!(min_x, MENU_MARGIN_PX);
        assert_eq!(min_y, MENU_MARGIN_PX);
    }
}

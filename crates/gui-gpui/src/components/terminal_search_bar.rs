//! Floating top-right terminal search bar state and reusable GPUI renderer for
//! Focus panes, Spatial Canvas cards, and detached terminal windows.

use bssh_gui_core::terminal::TerminalSearchMatch;
use gpui::{
    AnyElement, App, FontWeight, MouseButton, MouseDownEvent, Rgba, Window, div, prelude::*, px,
};

use crate::components::text_input::{TextFieldState, render_text_field};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, shadow_island};

/// Interactive state for a pane-scoped terminal find/search bar.
#[derive(Debug, Clone)]
pub struct TerminalSearchState {
    pub open: bool,
    pub focused: bool,
    pub query: TextFieldState,
    pub case_sensitive: bool,
    pub use_regex: bool,
    pub matches: Vec<TerminalSearchMatch>,
    pub active_index: usize,
    pub invalid_regex: bool,
}

impl Default for TerminalSearchState {
    fn default() -> Self {
        Self {
            open: false,
            focused: false,
            query: TextFieldState::new("Find in terminal..."),
            case_sensitive: false,
            use_regex: false,
            matches: Vec::new(),
            active_index: 0,
            invalid_regex: false,
        }
    }
}

impl TerminalSearchState {
    /// Opens the search bar and marks its query input as focused.
    pub fn open_and_focus(&mut self) {
        self.open = true;
        self.focused = true;
    }

    /// Closes the search bar and clears input focus.
    pub fn close(&mut self) {
        self.open = false;
        self.focused = false;
    }

    /// Advances to the next match (wrapping around) and returns its line index.
    pub fn next_match(&mut self) -> Option<i32> {
        if self.matches.is_empty() {
            return None;
        }
        self.active_index = (self.active_index + 1) % self.matches.len();
        self.matches.get(self.active_index).map(|m| m.line)
    }

    /// Moves to the previous match (wrapping around) and returns its line index.
    pub fn prev_match(&mut self) -> Option<i32> {
        if self.matches.is_empty() {
            return None;
        }
        self.active_index = (self.active_index + self.matches.len() - 1) % self.matches.len();
        self.matches.get(self.active_index).map(|m| m.line)
    }

    /// Returns the currently selected match, if any.
    #[must_use]
    pub fn active_match(&self) -> Option<&TerminalSearchMatch> {
        self.matches.get(self.active_index)
    }

    /// Formats a concise match counter label (e.g. `"3 / 18"`, `"0 / 0"`, `"Invalid regex"`).
    #[must_use]
    pub fn match_summary(&self) -> String {
        if self.invalid_regex {
            return "Invalid regex".to_owned();
        }
        if self.matches.is_empty() {
            return "0 / 0".to_owned();
        }
        let current = self.active_index.min(self.matches.len() - 1) + 1;
        format!("{current} / {}", self.matches.len())
    }
}

/// Callback invoked by interactive controls inside the floating terminal search bar.
pub type SearchBarAction = Box<dyn Fn(&mut Window, &mut App)>;

/// Event handlers wired by the hosting terminal view (Focus, Canvas card, or Detached window).
pub struct SearchBarCallbacks {
    pub on_focus: SearchBarAction,
    pub on_toggle_case: SearchBarAction,
    pub on_toggle_regex: SearchBarAction,
    pub on_prev: SearchBarAction,
    pub on_next: SearchBarAction,
    pub on_close: SearchBarAction,
}

/// Renders the compact floating top-right terminal search bar.
pub fn render_terminal_search_bar(
    state: &TerminalSearchState,
    tokens: &PaletteTokens,
    callbacks: SearchBarCallbacks,
) -> AnyElement {
    let has_matches = !state.matches.is_empty();
    let border_color = if state.invalid_regex {
        tokens.tint(tokens.status_err, 0.55)
    } else {
        tokens.dock_border()
    };
    let summary_color = if state.invalid_regex {
        tokens.status_err
    } else if has_matches {
        tokens.text_secondary
    } else {
        tokens.text_muted
    };

    let on_focus = callbacks.on_focus;
    let search_input = div().flex_1().min_w_0().child(
        render_text_field(
            "terminal-search-input",
            &state.query,
            state.focused,
            Some("search"),
            tokens,
        )
        .h(px(26.0))
        .px(px(7.0))
        .gap(px(6.0))
        .on_click(move |_ev, window, cx| {
            cx.stop_propagation();
            on_focus(window, cx);
        }),
    );

    let case_btn = toggle_chip(
        "terminal-search-case",
        "Aa",
        state.case_sensitive,
        tokens.accent_sage,
        tokens,
        callbacks.on_toggle_case,
    );
    let regex_accent = if state.invalid_regex && state.use_regex {
        tokens.status_err
    } else {
        tokens.accent_sage
    };
    let regex_btn = toggle_chip(
        "terminal-search-regex",
        ".*",
        state.use_regex,
        regex_accent,
        tokens,
        callbacks.on_toggle_regex,
    );

    let summary_badge = div()
        .flex()
        .items_center()
        .justify_center()
        .h(px(22.0))
        .px(px(5.0))
        .rounded(px(5.0))
        .bg(if state.invalid_regex {
            tokens.tint(tokens.status_err, 0.12)
        } else {
            tokens.tint(tokens.text_primary, 0.05)
        })
        .font_family(FONT_MONO)
        .text_size(px(10.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(summary_color)
        .whitespace_nowrap()
        .flex_shrink_0()
        .child(state.match_summary());

    let prev_btn = nav_icon_button(
        "terminal-search-prev",
        "chevron-up",
        has_matches,
        tokens,
        callbacks.on_prev,
    );
    let next_btn = nav_icon_button(
        "terminal-search-next",
        "chevron-down",
        has_matches,
        tokens,
        callbacks.on_next,
    );

    let hover_wash = tokens.hover_wash();
    let on_close = callbacks.on_close;
    let close_btn = div()
        .id("terminal-search-close")
        .flex()
        .items_center()
        .justify_center()
        .w(px(24.0))
        .h(px(24.0))
        .flex_shrink_0()
        .rounded(px(6.0))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_wash))
        .on_click(move |_ev, window, cx| {
            cx.stop_propagation();
            on_close(window, cx);
        })
        .child(icon("x", 13.0, tokens.text_secondary));

    div()
        .id("terminal-search-bar")
        .occlude()
        .absolute()
        .top(px(8.0))
        .right(px(12.0))
        .w(px(360.0))
        .h(px(38.0))
        .px(px(6.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .rounded(px(10.0))
        .bg(tokens.dock_bg())
        .border_1()
        .border_color(border_color)
        .shadow(shadow_island())
        .on_mouse_down(MouseButton::Left, |_ev: &MouseDownEvent, _window, cx| {
            cx.stop_propagation();
        })
        .on_mouse_down(MouseButton::Right, |_ev: &MouseDownEvent, _window, cx| {
            cx.stop_propagation();
        })
        .child(search_input)
        .child(case_btn)
        .child(regex_btn)
        .child(summary_badge)
        .child(
            div()
                .w(px(1.0))
                .h(px(16.0))
                .flex_shrink_0()
                .bg(tokens.border_subtle),
        )
        .child(prev_btn)
        .child(next_btn)
        .child(close_btn)
        .into_any_element()
}

fn toggle_chip(
    id: &'static str,
    label: &'static str,
    active: bool,
    accent: Rgba,
    tokens: &PaletteTokens,
    on_toggle: SearchBarAction,
) -> AnyElement {
    let hover_bg = if active {
        tokens.tint(accent, 0.22)
    } else {
        tokens.hover_wash()
    };
    let fg = if active { accent } else { tokens.text_muted };
    let border = if active {
        tokens.tint(accent, 0.36)
    } else {
        tokens.tint(tokens.border_subtle, 0.0)
    };
    let bg = if active {
        tokens.tint(accent, 0.14)
    } else {
        tokens.tint(tokens.text_primary, 0.0)
    };

    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .w(px(24.0))
        .h(px(24.0))
        .flex_shrink_0()
        .rounded(px(5.0))
        .bg(bg)
        .border_1()
        .border_color(border)
        .font_family(FONT_MONO)
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .on_click(move |_ev, window, cx| {
            cx.stop_propagation();
            on_toggle(window, cx);
        })
        .child(label)
        .into_any_element()
}

fn nav_icon_button(
    id: &'static str,
    icon_name: &'static str,
    enabled: bool,
    tokens: &PaletteTokens,
    on_click: SearchBarAction,
) -> AnyElement {
    let hover_wash = tokens.hover_wash();
    let fg = if enabled {
        tokens.text_secondary
    } else {
        tokens.tint(tokens.text_muted, 0.45)
    };

    let base = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .w(px(22.0))
        .h(px(24.0))
        .flex_shrink_0()
        .rounded(px(5.0))
        .child(icon(icon_name, 13.0, fg));

    if enabled {
        base.cursor_pointer()
            .hover(move |s| s.bg(hover_wash))
            .on_click(move |_ev, window, cx| {
                cx.stop_propagation();
                on_click(window, cx);
            })
            .into_any_element()
    } else {
        base.cursor_default().into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_matches() -> Vec<TerminalSearchMatch> {
        vec![
            TerminalSearchMatch {
                line: -12,
                start_col: 0,
                end_col: 5,
            },
            TerminalSearchMatch {
                line: 0,
                start_col: 3,
                end_col: 8,
            },
            TerminalSearchMatch {
                line: 7,
                start_col: 10,
                end_col: 15,
            },
        ]
    }

    #[test]
    fn open_and_close_toggle_visibility_and_focus() {
        let mut state = TerminalSearchState::default();
        assert!(!state.open);
        assert!(!state.focused);

        state.open_and_focus();
        assert!(state.open);
        assert!(state.focused);

        state.close();
        assert!(!state.open);
        assert!(!state.focused);
    }

    #[test]
    fn match_navigation_wraps_in_both_directions() {
        let mut state = TerminalSearchState::default();
        assert_eq!(state.next_match(), None);
        assert_eq!(state.prev_match(), None);
        assert_eq!(state.active_match(), None);

        state.matches = sample_matches();
        assert_eq!(state.active_match().map(|m| m.line), Some(-12));

        assert_eq!(state.next_match(), Some(0));
        assert_eq!(state.next_match(), Some(7));
        assert_eq!(state.next_match(), Some(-12));

        assert_eq!(state.prev_match(), Some(7));
        assert_eq!(state.prev_match(), Some(0));
        assert_eq!(state.prev_match(), Some(-12));
    }

    #[test]
    fn match_summary_reports_empty_counts_and_invalid_regex() {
        let mut state = TerminalSearchState::default();
        assert_eq!(state.match_summary(), "0 / 0");

        state.matches = sample_matches();
        assert_eq!(state.match_summary(), "1 / 3");

        state.active_index = 2;
        assert_eq!(state.match_summary(), "3 / 3");

        // Out-of-bounds active_index clamps safely instead of overflowing display text.
        state.active_index = 9;
        assert_eq!(state.match_summary(), "3 / 3");

        state.invalid_regex = true;
        assert_eq!(state.match_summary(), "Invalid regex");
    }
}

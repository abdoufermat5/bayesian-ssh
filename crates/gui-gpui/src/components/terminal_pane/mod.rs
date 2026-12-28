//! Minimal GPU terminal pane chrome wrapping `TerminalElement` with 28px header,
//! copy-selection action, zoom reset badge, floating search bar, jump-to-bottom pill,
//! OSC 9;4 progress bar, and OSC 133 error diagnosis footer.

mod body;
mod chrome;

use bssh_gui_core::events::PqcBadge;
use bssh_gui_core::osc::{CommandBlock, OscProgress, ProgressState};
use bssh_gui_core::settings_store::CursorStyleSetting;
use bssh_gui_core::terminal::{GridPoint, SessionManager};
use bssh_gui_core::theme::ThemePalette;
use gpui::{AnyElement, Context, Entity, div, prelude::*, px};
use uuid::Uuid;

pub(crate) use self::body::render_jump_to_bottom_pill;
use self::body::render_terminal_body;
use self::chrome::{render_osc_command_banner, render_osc_progress_bar, render_pane_header};
use crate::app::BsshWorkspace;
use crate::components::terminal_search_bar::{SearchBarCallbacks, TerminalSearchState};
use crate::theme_bridge::PaletteTokens;

/// Props controlling a rendered GPU terminal pane instance.
pub struct TerminalPaneSpec {
    pub id_prefix: &'static str,
    pub session_id: Uuid,
    pub title: String,
    pub route: String,
    pub pqc: PqcBadge,
    pub font_family: String,
    pub font_size: f32,
    pub line_height: f32,
    pub cursor_style: CursorStyleSetting,
    pub cursor_blink: bool,
    pub focused: bool,
    pub detached: bool,
    pub allow_splits: bool,
    pub is_zoomed: bool,
    pub visual_bell_active: bool,
    pub foreign_workspace: Option<String>,
    pub sessions: SessionManager,
    pub palette: ThemePalette,
    pub selection: Option<(GridPoint, GridPoint)>,
    pub search: Option<TerminalSearchState>,
    pub hovered_link: Option<String>,
    pub progress: Option<OscProgress>,
    pub last_command: Option<CommandBlock>,
}

/// Builds pane-scoped `SearchBarCallbacks` wired to `BsshWorkspace` search actions.
pub(crate) fn workspace_search_bar_callbacks(
    workspace: Entity<BsshWorkspace>,
    sid: Uuid,
) -> SearchBarCallbacks {
    let on_focus_ws = workspace.clone();
    let on_case_ws = workspace.clone();
    let on_regex_ws = workspace.clone();
    let on_prev_ws = workspace.clone();
    let on_next_ws = workspace.clone();
    let on_close_ws = workspace;

    SearchBarCallbacks {
        on_focus: Box::new(move |window, cx| {
            on_focus_ws.update(cx, |ws, cx| {
                ws.core.set_active_session(sid);
                ws.open_terminal_search(sid);
                window.focus(&ws.focus_handle, cx);
                cx.notify();
            });
        }),
        on_toggle_case: Box::new(move |window, cx| {
            on_case_ws.update(cx, |ws, cx| {
                ws.toggle_terminal_search_case(sid);
                window.focus(&ws.focus_handle, cx);
                cx.notify();
            });
        }),
        on_toggle_regex: Box::new(move |window, cx| {
            on_regex_ws.update(cx, |ws, cx| {
                ws.toggle_terminal_search_regex(sid);
                window.focus(&ws.focus_handle, cx);
                cx.notify();
            });
        }),
        on_prev: Box::new(move |window, cx| {
            on_prev_ws.update(cx, |ws, cx| {
                ws.step_terminal_search(sid, false);
                window.focus(&ws.focus_handle, cx);
                cx.notify();
            });
        }),
        on_next: Box::new(move |window, cx| {
            on_next_ws.update(cx, |ws, cx| {
                ws.step_terminal_search(sid, true);
                window.focus(&ws.focus_handle, cx);
                cx.notify();
            });
        }),
        on_close: Box::new(move |window, cx| {
            on_close_ws.update(cx, |ws, cx| {
                ws.close_terminal_search(sid);
                window.focus(&ws.focus_handle, cx);
                cx.notify();
            });
        }),
    }
}

/// Renders a crisp GPU terminal pane powered directly by `TerminalElement`.
pub fn render_terminal_pane(
    spec: TerminalPaneSpec,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let border_col = if spec.focused {
        tokens.tint(tokens.accent_sage, 0.55)
    } else {
        tokens.border_subtle
    };
    let id_prefix = spec.id_prefix;
    let sid = spec.session_id;
    let progress = spec.progress;
    let last_command = spec.last_command.clone();
    let header = render_pane_header(&spec, tokens, cx);

    let mut container = div()
        .id((id_prefix, 0usize))
        .flex()
        .flex_col()
        .w_full()
        .h_full()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
        .rounded(px(8.0))
        .bg(tokens.bg_base)
        .border_1()
        .border_color(border_col)
        .child(header);

    // Optional 2px OSC 9;4 progress bar immediately under pane header
    if let Some(ref prog) = progress
        && !matches!(prog.state, ProgressState::Hidden)
    {
        container = container.child(render_osc_progress_bar(prog, tokens));
    }

    // Main GPU terminal canvas filling 100% of remaining width & height
    container = container.child(render_terminal_body(spec, tokens, cx));

    // Optional OSC 133 error footer + 1-click Diagnose Error
    if let Some(ref cmd) = last_command {
        container = container.child(render_osc_command_banner(id_prefix, sid, cmd, tokens, cx));
    }

    container.into_any_element()
}

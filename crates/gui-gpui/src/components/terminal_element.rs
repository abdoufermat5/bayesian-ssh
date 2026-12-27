//! Hardware-accelerated GPU terminal element implementing `gpui::Element`.
//!
//! Renders cell backgrounds, selection highlights, cursor geometry, and pre-shaped
//! monospace glyph runs directly into GPUI's scene graph with live PTY auto-resize,
//! smooth scrollback wheel support, and exact cell-coordinate mouse selection.

use std::cell::RefCell;
use std::collections::HashMap;
use std::panic;
use std::sync::Arc;

use bssh_gui_core::terminal::{SessionManager, TerminalGridSnapshot};
use bssh_gui_core::theme::{RgbaColor, ThemePalette};
use gpui::{
    App, BorderStyle, Bounds, ContentMask, CursorStyle, DispatchPhase, Element, ElementId, Entity,
    Font, FontStyle, FontWeight, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Rgba,
    ScrollDelta, ScrollEvent, ShapedLine, SharedString, Style, TextAlign, TextRun, UnderlineStyle,
    Window, fill, outline, point, px, relative, size,
};
use uuid::Uuid;

use crate::app::BsshWorkspace;
use crate::theme_bridge::{FONT_MONO, PaletteTokens};
use crate::views::detached_terminal::DetachedTerminalWindow;

/// Owner view hosting a `TerminalElement` (either main workspace or a detached popout window).
#[derive(Clone)]
pub enum TerminalHost {
    Main(Entity<BsshWorkspace>),
    Detached(Entity<DetachedTerminalWindow>),
}

impl From<Entity<BsshWorkspace>> for TerminalHost {
    fn from(entity: Entity<BsshWorkspace>) -> Self {
        Self::Main(entity)
    }
}

impl From<Entity<DetachedTerminalWindow>> for TerminalHost {
    fn from(entity: Entity<DetachedTerminalWindow>) -> Self {
        Self::Detached(entity)
    }
}

/// Inner horizontal padding inside the GPU terminal canvas (pixels).
const TERMINAL_PAD_X: f32 = 10.0;

/// Inner vertical padding inside the GPU terminal canvas (pixels).
const TERMINAL_PAD_Y: f32 = 6.0;

/// Hardware-accelerated GPU terminal grid element.
///
/// Implements `gpui::Element` directly (and therefore `gpui::IntoElement` via GPUI's
/// blanket implementation), eliminating DOM-style per-cell `div` overhead.
pub struct TerminalElement {
    session_id: Uuid,
    sessions: SessionManager,
    palette: ThemePalette,
    tokens: PaletteTokens,
    font_size: f32,
    line_height_ratio: f32,
    focused: bool,
    selection: Option<((usize, usize), (usize, usize))>,
    host: TerminalHost,
}

impl TerminalElement {
    /// Creates a new GPU terminal element bound to a live `SessionManager` session.
    #[expect(
        clippy::too_many_arguments,
        reason = "TerminalElement owns layout metrics, palette tokens, selection state, and host handle for direct GPU painting"
    )]
    pub fn new(
        session_id: Uuid,
        sessions: SessionManager,
        palette: ThemePalette,
        tokens: PaletteTokens,
        font_size: f32,
        line_height_ratio: f32,
        focused: bool,
        selection: Option<((usize, usize), (usize, usize))>,
        host: impl Into<TerminalHost>,
    ) -> Self {
        Self {
            session_id,
            sessions,
            palette,
            tokens,
            font_size,
            line_height_ratio,
            focused,
            selection,
            host: host.into(),
        }
    }
}

type BgQuadList = Vec<(Bounds<Pixels>, Rgba)>;
type ShapedLineList = Vec<(Point<Pixels>, Arc<ShapedLine>)>;

/// Pre-computed GPU scene primitives produced during `Element::prepaint` and consumed in `paint`.
pub struct TerminalPrepaintState {
    hitbox: Hitbox,
    content_origin: Point<Pixels>,
    cell_width: Pixels,
    line_height: Pixels,
    cols: usize,
    rows: usize,
    bg_quads: BgQuadList,
    selection_quads: Vec<Bounds<Pixels>>,
    cursor_rect: Option<Bounds<Pixels>>,
    shaped_lines: ShapedLineList,
    snapshot: Option<Arc<TerminalGridSnapshot>>,
}

struct CachedTerminalRows {
    snapshot: Arc<TerminalGridSnapshot>,
    font_size_bits: u32,
    line_height_bits: u32,
    base_bg_bits: [u32; 4],
    bg_runs: Vec<(usize, usize, usize, Rgba)>,
    row_lines: Vec<Option<Arc<ShapedLine>>>,
}

const MAX_CACHED_TERMINALS: usize = 16;

thread_local! {
    static CELL_WIDTH_CACHE: RefCell<HashMap<u32, Pixels>> = RefCell::new(HashMap::new());
    static TERMINAL_ROW_CACHE: RefCell<HashMap<Uuid, CachedTerminalRows>> =
        RefCell::new(HashMap::new());
}

#[inline]
fn rgba_bits(c: Rgba) -> [u32; 4] {
    [c.r.to_bits(), c.g.to_bits(), c.b.to_bits(), c.a.to_bits()]
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct RunStyleKey {
    fg: RgbaColor,
    bold: bool,
    italic: bool,
    underline: bool,
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = TerminalPrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            size: size(relative(1.0).into(), relative(1.0).into()),
            min_size: size(px(0.0).into(), px(0.0).into()),
            flex_grow: 1.0,
            ..Default::default()
        };
        let layout_id = window.request_layout(style, [], cx);
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let t_prepaint = std::time::Instant::now();
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);

        let clamped_font_size = self.font_size.clamp(9.0, 32.0);
        let font_size = px(clamped_font_size);
        let font_size_bits = clamped_font_size.to_bits();
        let line_height_f32 = (clamped_font_size * self.line_height_ratio.clamp(1.0, 2.2))
            .round()
            .max(12.0);
        let line_height = px(line_height_f32);
        let line_height_bits = line_height_f32.to_bits();

        let base_font = Font {
            family: FONT_MONO.into(),
            weight: FontWeight::NORMAL,
            style: FontStyle::Normal,
            ..Default::default()
        };

        // Measure exact monospace advance width once per font size and cache it on the UI thread.
        let cell_width = CELL_WIDTH_CACHE.with(|cache| {
            let mut map = cache.borrow_mut();
            if let Some(&cached) = map.get(&font_size_bits) {
                return cached;
            }
            let probe_run = TextRun {
                len: 1,
                font: base_font.clone(),
                color: self.tokens.text_primary.into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let probe_line = window.text_system().shape_line(
                SharedString::new_static("M"),
                font_size,
                &[probe_run],
                None,
            );
            let measured_width = probe_line.width();
            let width = if measured_width.as_f32() > 1.0 {
                measured_width
            } else {
                px((clamped_font_size * 0.6).max(6.0))
            };
            if map.len() >= 32 {
                map.clear();
            }
            map.insert(font_size_bits, width);
            width
        });

        let pad_x = px(TERMINAL_PAD_X);
        let pad_y = px(TERMINAL_PAD_Y);
        let content_origin = point(bounds.left() + pad_x, bounds.top() + pad_y);
        let usable_width = (bounds.size.width - pad_x * 2.0).max(cell_width);
        let usable_height = (bounds.size.height - pad_y * 2.0).max(line_height);

        let cols_u16 = ((usable_width / cell_width).floor() as u16).clamp(20, 400);
        let rows_u16 = ((usable_height / line_height).floor() as u16).clamp(5, 200);

        // Automatically resize the PTY & terminal emulator grid whenever layout bounds change.
        if bounds.size.width.as_f32() > 20.0
            && bounds.size.height.as_f32() > 20.0
            && self.sessions.grid_dimensions(self.session_id)
                != Some((cols_u16 as usize, rows_u16 as usize))
        {
            let _ = self.sessions.resize(self.session_id, cols_u16, rows_u16);
        }

        let Some(snapshot) = self
            .sessions
            .snapshot_grid_shared(self.session_id, &self.palette)
        else {
            return TerminalPrepaintState {
                hitbox,
                content_origin,
                cell_width,
                line_height,
                cols: cols_u16 as usize,
                rows: rows_u16 as usize,
                bg_quads: Vec::new(),
                selection_quads: Vec::new(),
                cursor_rect: None,
                shaped_lines: Vec::new(),
                snapshot: None,
            };
        };

        let normalized_sel = self.selection.map(|(a, b)| normalize_selection(a, b));
        let base_bg_bits = rgba_bits(self.tokens.bg_base);
        let mut selection_quads: Vec<Bounds<Pixels>> = Vec::new();
        if let Some(((start_col, start_row), (end_col, end_row))) = normalized_sel {
            for (row_idx, row_cells) in snapshot.lines.iter().enumerate() {
                let row_cols = row_cells.len();
                if row_idx >= start_row && row_idx <= end_row && row_cols > 0 {
                    let max_col = row_cols - 1;
                    let row_sel_start = if row_idx == start_row {
                        start_col.min(max_col)
                    } else {
                        0
                    };
                    let row_sel_end = if row_idx == end_row {
                        end_col.min(max_col)
                    } else {
                        max_col
                    };
                    if row_sel_start <= row_sel_end {
                        let row_y = content_origin.y + line_height * row_idx as f32;
                        selection_quads.push(Bounds {
                            origin: point(
                                content_origin.x + cell_width * row_sel_start as f32,
                                row_y,
                            ),
                            size: size(
                                cell_width * (row_sel_end - row_sel_start + 1) as f32,
                                line_height,
                            ),
                        });
                    }
                }
            }
        }

        // Fast-path & incremental per-row shaping cache keyed by ABA-proof Arc<TerminalGridSnapshot>.
        let mut shaped_count = 0usize;
        let mut cache_hit = false;
        let (bg_quads, shaped_lines): (BgQuadList, ShapedLineList) =
            TERMINAL_ROW_CACHE.with(|cache| {
                let mut map = cache.borrow_mut();

                // 1. Exact snapshot pointer + style match: zero cell scanning, zero text shaping.
                if let Some(cached) = map.get(&self.session_id)
                    && Arc::ptr_eq(&cached.snapshot, &snapshot)
                    && cached.font_size_bits == font_size_bits
                    && cached.line_height_bits == line_height_bits
                    && cached.base_bg_bits == base_bg_bits
                {
                    cache_hit = true;
                    let bg_quads = cached
                        .bg_runs
                        .iter()
                        .map(|&(row_idx, start_col, span, color)| {
                            (
                                Bounds {
                                    origin: point(
                                        content_origin.x + cell_width * start_col as f32,
                                        content_origin.y + line_height * row_idx as f32,
                                    ),
                                    size: size(cell_width * span as f32, line_height),
                                },
                                color,
                            )
                        })
                        .collect();
                    let shaped_lines = cached
                        .row_lines
                        .iter()
                        .enumerate()
                        .filter_map(|(row_idx, line)| {
                            line.as_ref().map(|arc| {
                                (
                                    point(
                                        content_origin.x,
                                        content_origin.y + line_height * row_idx as f32,
                                    ),
                                    Arc::clone(arc),
                                )
                            })
                        })
                        .collect();
                    return (bg_quads, shaped_lines);
                }

                // 2. Snapshot changed: reuse unchanged rows from the previous snapshot when font matches.
                let prev = map.remove(&self.session_id);
                let can_reuse_rows = prev.as_ref().is_some_and(|p| {
                    p.font_size_bits == font_size_bits && p.line_height_bits == line_height_bits
                });

                let mut bg_runs: Vec<(usize, usize, usize, Rgba)> = Vec::new();
                let mut row_lines: Vec<Option<Arc<ShapedLine>>> =
                    Vec::with_capacity(snapshot.lines.len());

                for (row_idx, row_cells) in snapshot.lines.iter().enumerate() {
                    let row_cols = row_cells.len();

                    // Coalesce contiguous non-default background runs into single GPU quads.
                    let mut bg_run: Option<(usize, Rgba)> = None;
                    for (col_idx, cell) in row_cells.iter().enumerate() {
                        let candidate = rgba_from_core(cell.bg);
                        let non_default =
                            candidate.a > 0.01 && !is_base_bg(candidate, self.tokens.bg_base);
                        match (bg_run, non_default) {
                            (Some((_, prev_bg)), true) if prev_bg == candidate => {}
                            (Some((start_col, prev_bg)), true) => {
                                bg_runs.push((row_idx, start_col, col_idx - start_col, prev_bg));
                                bg_run = Some((col_idx, candidate));
                            }
                            (Some((start_col, prev_bg)), false) => {
                                bg_runs.push((row_idx, start_col, col_idx - start_col, prev_bg));
                                bg_run = None;
                            }
                            (None, true) => {
                                bg_run = Some((col_idx, candidate));
                            }
                            (None, false) => {}
                        }
                    }
                    if let Some((start_col, prev_bg)) = bg_run {
                        bg_runs.push((row_idx, start_col, row_cols - start_col, prev_bg));
                    }

                    // Reuse shaped line directly if every cell in this row matches the previous frame.
                    if can_reuse_rows
                        && let Some(ref prev_entry) = prev
                        && prev_entry.snapshot.lines.get(row_idx) == Some(row_cells)
                        && let Some(prev_line) = prev_entry.row_lines.get(row_idx)
                    {
                        row_lines.push(prev_line.clone());
                        continue;
                    }

                    // Trim trailing blank spaces to avoid unnecessary text shaping on empty space.
                    let last_visible = row_cells
                        .iter()
                        .rposition(|cell| sanitize_cell_char(cell.ch) != ' ' || cell.underline)
                        .map(|idx| idx + 1)
                        .unwrap_or(0);

                    if last_visible == 0 {
                        row_lines.push(None);
                        continue;
                    }

                    let mut line_text = String::with_capacity(last_visible);
                    let mut runs: Vec<TextRun> = Vec::new();
                    let mut active_key: Option<RunStyleKey> = None;

                    for cell in row_cells.iter().take(last_visible) {
                        let ch = sanitize_cell_char(cell.ch);
                        let byte_len = ch.len_utf8();
                        line_text.push(ch);

                        let key = RunStyleKey {
                            fg: cell.fg,
                            bold: cell.bold,
                            italic: cell.italic,
                            underline: cell.underline,
                        };

                        if active_key == Some(key)
                            && let Some(last_run) = runs.last_mut()
                        {
                            last_run.len += byte_len;
                        } else {
                            let fg_hsla: Hsla = rgba_from_core(cell.fg).into();
                            let mut font = base_font.clone();
                            if cell.bold {
                                font.weight = FontWeight::BOLD;
                            }
                            if cell.italic {
                                font.style = FontStyle::Italic;
                            }
                            let underline = cell.underline.then(|| UnderlineStyle {
                                thickness: px(1.0),
                                color: Some(fg_hsla),
                                wavy: false,
                            });
                            runs.push(TextRun {
                                len: byte_len,
                                font,
                                color: fg_hsla,
                                background_color: None,
                                underline,
                                strikethrough: None,
                            });
                            active_key = Some(key);
                        }
                    }

                    if !line_text.is_empty() {
                        let shaped = Arc::new(window.text_system().shape_line(
                            SharedString::from(line_text),
                            font_size,
                            &runs,
                            Some(cell_width),
                        ));
                        shaped_count += 1;
                        row_lines.push(Some(shaped));
                    } else {
                        row_lines.push(None);
                    }
                }

                let bg_quads = bg_runs
                    .iter()
                    .map(|&(row_idx, start_col, span, color)| {
                        (
                            Bounds {
                                origin: point(
                                    content_origin.x + cell_width * start_col as f32,
                                    content_origin.y + line_height * row_idx as f32,
                                ),
                                size: size(cell_width * span as f32, line_height),
                            },
                            color,
                        )
                    })
                    .collect();
                let shaped_lines = row_lines
                    .iter()
                    .enumerate()
                    .filter_map(|(row_idx, line)| {
                        line.as_ref().map(|arc| {
                            (
                                point(
                                    content_origin.x,
                                    content_origin.y + line_height * row_idx as f32,
                                ),
                                Arc::clone(arc),
                            )
                        })
                    })
                    .collect();

                if map.len() >= MAX_CACHED_TERMINALS {
                    map.clear();
                }
                map.insert(
                    self.session_id,
                    CachedTerminalRows {
                        snapshot: Arc::clone(&snapshot),
                        font_size_bits,
                        line_height_bits,
                        base_bg_bits,
                        bg_runs,
                        row_lines,
                    },
                );

                (bg_quads, shaped_lines)
            });

        let cursor_rect =
            if snapshot.cursor_row < snapshot.rows && snapshot.cursor_col < snapshot.cols {
                Some(Bounds {
                    origin: point(
                        content_origin.x + cell_width * snapshot.cursor_col as f32,
                        content_origin.y + line_height * snapshot.cursor_row as f32,
                    ),
                    size: size(cell_width, line_height),
                })
            } else {
                None
            };

        tracing::debug!(
            target: "bssh_perf",
            prepaint_ms = format_args!("{:.2}", t_prepaint.elapsed().as_secs_f64() * 1000.0),
            rows = snapshot.rows,
            cols = snapshot.cols,
            shaped_lines = shaped_lines.len(),
            newly_shaped = shaped_count,
            cache_hit,
            bg_quads = bg_quads.len(),
            "TerminalElement::prepaint"
        );
        TerminalPrepaintState {
            hitbox,
            content_origin,
            cell_width,
            line_height,
            cols: snapshot.cols.max(1),
            rows: snapshot.rows.max(1),
            bg_quads,
            selection_quads,
            cursor_rect,
            shaped_lines,
            snapshot: Some(snapshot),
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.set_cursor_style(CursorStyle::IBeam, &prepaint.hitbox);

        let session_id = self.session_id;
        let content_origin = prepaint.content_origin;
        let cell_width = prepaint.cell_width;
        let line_height = prepaint.line_height;
        let cols = prepaint.cols;
        let rows = prepaint.rows;

        // MouseDown: focus workspace + activate session + start drag / word / line selection.
        let down_snapshot = prepaint.snapshot.clone();
        let down_hitbox = prepaint.hitbox.clone();
        let down_host = self.host.clone();
        window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble
                || ev.button != MouseButton::Left
                || !bounds.contains(&ev.position)
                || !down_hitbox.is_hovered_at(ev.position, window)
            {
                return;
            }
            let cell = point_to_cell(
                ev.position,
                content_origin,
                cell_width,
                line_height,
                cols,
                rows,
            );
            let (next_selecting, next_selection) = match ev.click_count {
                2 => {
                    let (start_col, end_col) = down_snapshot
                        .as_deref()
                        .map(|snap| word_bounds_in_snapshot(snap, cell.1, cell.0, cols))
                        .unwrap_or((cell.0, cell.0));
                    (
                        None,
                        Some((session_id, (start_col, cell.1), (end_col, cell.1))),
                    )
                }
                count if count >= 3 => {
                    let max_col = cols.saturating_sub(1);
                    (None, Some((session_id, (0, cell.1), (max_col, cell.1))))
                }
                _ => (Some((session_id, cell)), Some((session_id, cell, cell))),
            };
            match &down_host {
                TerminalHost::Main(ws_entity) => {
                    ws_entity.update(cx, |ws, cx| {
                        ws.core.set_active_session(session_id);
                        window.focus(&ws.focus_handle, cx);
                        ws.selecting_terminal = next_selecting;
                        ws.term_selection = next_selection;
                        cx.notify();
                    });
                }
                TerminalHost::Detached(det_entity) => {
                    det_entity.update(cx, |det, cx| {
                        window.focus(&det.focus_handle, cx);
                        det.selecting_terminal = next_selecting;
                        det.term_selection = next_selection;
                        cx.notify();
                    });
                }
            }
        });

        // MouseMove: live drag selection extending smoothly to edge even outside bounds.
        let move_host = self.host.clone();
        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _window, cx| {
            if phase != DispatchPhase::Bubble || !ev.dragging() {
                return;
            }
            let cell = point_to_cell(
                ev.position,
                content_origin,
                cell_width,
                line_height,
                cols,
                rows,
            );
            match &move_host {
                TerminalHost::Main(ws_entity) => {
                    ws_entity.update(cx, |ws, cx| {
                        if let Some((sel_sid, anchor)) = ws.selecting_terminal
                            && sel_sid == session_id
                        {
                            let next = Some((session_id, anchor, cell));
                            if ws.term_selection != next {
                                ws.term_selection = next;
                                cx.notify();
                            }
                        }
                    });
                }
                TerminalHost::Detached(det_entity) => {
                    det_entity.update(cx, |det, cx| {
                        if let Some((sel_sid, anchor)) = det.selecting_terminal
                            && sel_sid == session_id
                        {
                            let next = Some((session_id, anchor, cell));
                            if det.term_selection != next {
                                det.term_selection = next;
                                cx.notify();
                            }
                        }
                    });
                }
            }
        });

        // MouseUp: finalize drag selection; clear selection if click had zero drag span.
        let up_host = self.host.clone();
        window.on_mouse_event(move |ev: &MouseUpEvent, phase, _window, cx| {
            if phase != DispatchPhase::Bubble || ev.button != MouseButton::Left {
                return;
            }
            let cell = point_to_cell(
                ev.position,
                content_origin,
                cell_width,
                line_height,
                cols,
                rows,
            );
            match &up_host {
                TerminalHost::Main(ws_entity) => {
                    ws_entity.update(cx, |ws, cx| {
                        if let Some((sel_sid, anchor)) = ws.selecting_terminal
                            && sel_sid == session_id
                        {
                            ws.selecting_terminal = None;
                            ws.term_selection =
                                (anchor != cell).then_some((session_id, anchor, cell));
                            cx.notify();
                        }
                    });
                }
                TerminalHost::Detached(det_entity) => {
                    det_entity.update(cx, |det, cx| {
                        if let Some((sel_sid, anchor)) = det.selecting_terminal
                            && sel_sid == session_id
                        {
                            det.selecting_terminal = None;
                            det.term_selection =
                                (anchor != cell).then_some((session_id, anchor, cell));
                            cx.notify();
                        }
                    });
                }
            }
        });

        // ScrollEvent: scroll terminal viewport through scrollback history.
        let scroll_hitbox = prepaint.hitbox.clone();
        let scroll_sessions = self.sessions.clone();
        let scroll_host = self.host.clone();
        window.on_mouse_event(move |ev: &ScrollEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble
                || !bounds.contains(&ev.position)
                || !scroll_hitbox.should_handle_scroll(window)
            {
                return;
            }
            let delta_lines = scroll_delta_to_lines(ev.delta, line_height);
            if delta_lines != 0 {
                scroll_sessions.scroll_display(session_id, delta_lines);
                match &scroll_host {
                    TerminalHost::Main(ws_entity) => {
                        ws_entity.update(cx, |_ws, cx| cx.notify());
                    }
                    TerminalHost::Detached(det_entity) => {
                        det_entity.update(cx, |_det, cx| cx.notify());
                    }
                }
            }
        });

        // Clip all GPU drawing strictly to the terminal viewport bounds.
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            // 1. Solid terminal base fill.
            window.paint_quad(fill(bounds, self.tokens.bg_base));

            // 2. Coalesced non-default cell background quads.
            for (rect, bg) in &prepaint.bg_quads {
                window.paint_quad(fill(*rect, *bg));
            }

            // 3. Selection highlight quads.
            let sel_fill = self.tokens.tint(self.tokens.accent_sage, 0.28);
            for rect in &prepaint.selection_quads {
                window.paint_quad(fill(*rect, sel_fill));
            }

            // 4. Cursor geometry: translucent block + crisp 2px bar when focused,
            //    crisp 1px hollow outline when unfocused.
            if let Some(cursor_rect) = prepaint.cursor_rect {
                if self.focused {
                    window.paint_quad(fill(
                        cursor_rect,
                        self.tokens.tint(self.tokens.accent_sage, 0.20),
                    ));
                    let bar_rect = Bounds {
                        origin: cursor_rect.origin,
                        size: size(px(2.0), cursor_rect.size.height),
                    };
                    window.paint_quad(fill(bar_rect, self.tokens.accent_sage));
                } else {
                    window.paint_quad(outline(
                        cursor_rect,
                        self.tokens.tint(self.tokens.accent_sage, 0.72),
                        BorderStyle::Solid,
                    ));
                }
            }

            // 5. Pre-shaped monospace glyph runs.
            for (origin, shaped_line) in &prepaint.shaped_lines {
                let _ = shaped_line.paint(*origin, line_height, TextAlign::Left, None, window, cx);
            }
        });
    }
}

#[inline]
fn rgba_from_core(c: RgbaColor) -> Rgba {
    let (r, g, b, a) = c.as_f32_rgba();
    Rgba { r, g, b, a }
}

#[inline]
fn is_base_bg(bg: Rgba, base: Rgba) -> bool {
    (bg.r - base.r).abs() < 0.02 && (bg.g - base.g).abs() < 0.02 && (bg.b - base.b).abs() < 0.02
}

#[inline]
fn sanitize_cell_char(ch: char) -> char {
    if ch == '\0' || ch == '\n' || ch == '\r' {
        ' '
    } else {
        ch
    }
}

#[inline]
fn normalize_selection(a: (usize, usize), b: (usize, usize)) -> ((usize, usize), (usize, usize)) {
    if (a.1, a.0) <= (b.1, b.0) {
        (a, b)
    } else {
        (b, a)
    }
}

fn point_to_cell(
    pos: Point<Pixels>,
    content_origin: Point<Pixels>,
    cell_width: Pixels,
    line_height: Pixels,
    cols: usize,
    rows: usize,
) -> (usize, usize) {
    let cw = cell_width.as_f32().max(1.0);
    let lh = line_height.as_f32().max(1.0);
    let rel_x = (pos.x - content_origin.x).as_f32();
    let rel_y = (pos.y - content_origin.y).as_f32();

    let max_col = cols.saturating_sub(1);
    let max_row = rows.saturating_sub(1);

    let col = if rel_x <= 0.0 {
        0
    } else {
        ((rel_x / cw).floor() as usize).min(max_col)
    };
    let row = if rel_y <= 0.0 {
        0
    } else {
        ((rel_y / lh).floor() as usize).min(max_row)
    };
    (col, row)
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/' | ':' | '~' | '@')
}

fn word_bounds_in_snapshot(
    snapshot: &TerminalGridSnapshot,
    row: usize,
    col: usize,
    cols: usize,
) -> (usize, usize) {
    let Some(row_cells) = snapshot.lines.get(row) else {
        return (col, col);
    };
    if row_cells.is_empty() {
        return (0, 0);
    }

    let max_end = row_cells.len().min(cols).saturating_sub(1);
    let idx = col.min(max_end);
    let target = sanitize_cell_char(row_cells[idx].ch);
    let target_is_word = is_word_char(target);
    let target_is_space = target.is_whitespace();

    let matches_class = |ch: char| {
        if target_is_word {
            is_word_char(ch)
        } else if target_is_space {
            ch.is_whitespace()
        } else {
            !is_word_char(ch) && !ch.is_whitespace()
        }
    };

    let mut start = idx;
    while start > 0 && matches_class(sanitize_cell_char(row_cells[start - 1].ch)) {
        start -= 1;
    }
    let mut end = idx;
    while end < max_end && matches_class(sanitize_cell_char(row_cells[end + 1].ch)) {
        end += 1;
    }
    (start, end)
}

fn scroll_delta_to_lines(delta: ScrollDelta, line_height: Pixels) -> i32 {
    match delta {
        ScrollDelta::Lines(pt) => {
            let y = pt.y;
            if y.abs() < f32::EPSILON {
                0
            } else if y > 0.0 {
                (y * 3.0).round().max(1.0) as i32
            } else {
                (y * 3.0).round().min(-1.0) as i32
            }
        }
        ScrollDelta::Pixels(pt) => {
            let px_y = pt.y.as_f32();
            let lh = line_height.as_f32().max(1.0);
            let lines = (px_y / lh).round() as i32;
            if lines == 0 && px_y.abs() >= 4.0 {
                if px_y > 0.0 { 1 } else { -1 }
            } else {
                lines
            }
        }
    }
}

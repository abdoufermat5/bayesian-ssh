//! GPU scene painting for terminal backgrounds, selection quads, cursor, and glyph runs.

use gpui::{
    App, BorderStyle, Bounds, ContentMask, CursorStyle, Pixels, TextAlign, Window, fill, outline,
    px, size,
};

use super::{TerminalElement, TerminalPrepaintState};

pub(super) fn paint_terminal(
    el: &TerminalElement,
    bounds: Bounds<Pixels>,
    prepaint: &TerminalPrepaintState,
    window: &mut Window,
    cx: &mut App,
) {
    window.set_cursor_style(CursorStyle::IBeam, &prepaint.hitbox);
    let line_height = prepaint.line_height;

    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        // 1. Solid terminal base fill.
        window.paint_quad(fill(bounds, el.tokens.bg_base));

        // 2. Coalesced non-default cell background quads.
        for (rect, bg) in &prepaint.bg_quads {
            window.paint_quad(fill(*rect, *bg));
        }

        // 3. Selection highlight quads.
        let sel_fill = el.tokens.tint(el.tokens.accent_sage, 0.28);
        for rect in &prepaint.selection_quads {
            window.paint_quad(fill(*rect, sel_fill));
        }

        // 4. Cursor geometry: translucent block + crisp 2px bar when focused,
        //    crisp 1px hollow outline when unfocused.
        if let Some(cursor_rect) = prepaint.cursor_rect {
            if el.focused {
                window.paint_quad(fill(
                    cursor_rect,
                    el.tokens.tint(el.tokens.accent_sage, 0.20),
                ));
                let bar_rect = Bounds {
                    origin: cursor_rect.origin,
                    size: size(px(2.0), cursor_rect.size.height),
                };
                window.paint_quad(fill(bar_rect, el.tokens.accent_sage));
            } else {
                window.paint_quad(outline(
                    cursor_rect,
                    el.tokens.tint(el.tokens.accent_sage, 0.72),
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

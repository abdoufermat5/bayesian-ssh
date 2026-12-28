//! GPU scene painting for terminal backgrounds, search/selection quads, cursor, glyphs,
//! visual bell flashes, and thin scrollback indicator thumbs.

use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    App, BorderStyle, Bounds, ContentMask, Corners, CursorStyle, Edges, Pixels, TextAlign, Window,
    fill, outline, point, px, quad, size, transparent_black,
};

use super::{RenderedCursorShape, SCROLLBAR_THUMB_WIDTH, TerminalElement, TerminalPrepaintState};

const CURSOR_BLINK_INTERVAL_MS: u128 = 530;
const CURSOR_BAR_THICKNESS_PX: f32 = 2.0;

fn cursor_blink_on() -> bool {
    let elapsed_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    (elapsed_ms / CURSOR_BLINK_INTERVAL_MS).is_multiple_of(2)
}

pub(super) fn paint_terminal(
    el: &TerminalElement,
    bounds: Bounds<Pixels>,
    prepaint: &TerminalPrepaintState,
    window: &mut Window,
    cx: &mut App,
) {
    let pointer = if prepaint.hyperlink_hovered {
        CursorStyle::PointingHand
    } else {
        CursorStyle::IBeam
    };
    window.set_cursor_style(pointer, &prepaint.hitbox);
    let line_height = prepaint.line_height;

    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        // 1. Solid terminal base fill.
        window.paint_quad(fill(bounds, el.tokens.bg_base));

        // 2. Coalesced non-default cell background quads.
        for (rect, bg) in &prepaint.bg_quads {
            window.paint_quad(fill(*rect, *bg));
        }

        // 3. Search match highlight quads (passive vs active).
        if !prepaint.search_quads.is_empty() {
            let passive_fill = el.tokens.tint(el.tokens.ai_amber, 0.24);
            let active_fill = el.tokens.tint(el.tokens.ai_amber, 0.58);
            for &(rect, is_active) in &prepaint.search_quads {
                window.paint_quad(fill(
                    rect,
                    if is_active { active_fill } else { passive_fill },
                ));
            }
        }

        // 4. Grid-anchored selection highlight quads.
        if !prepaint.selection_quads.is_empty() {
            let sel_fill = el.tokens.tint(el.tokens.accent_sage, 0.28);
            for rect in &prepaint.selection_quads {
                window.paint_quad(fill(*rect, sel_fill));
            }
        }

        // 5. Cursor geometry (respects DECTCEM, DECSCUSR, user preference, focus, and blink).
        let blink_visible = if el.options.cursor_blink && el.options.focused {
            cursor_blink_on()
        } else {
            true
        };
        if blink_visible && let Some(cursor) = prepaint.cursor_draw {
            let accent = el.tokens.accent_sage;
            let unfocused_accent = el.tokens.tint(accent, 0.72);
            match cursor.shape {
                RenderedCursorShape::Block => {
                    if el.options.focused {
                        window.paint_quad(fill(cursor.rect, el.tokens.tint(accent, 0.20)));
                        let bar_rect = Bounds {
                            origin: cursor.rect.origin,
                            size: size(px(CURSOR_BAR_THICKNESS_PX), cursor.rect.size.height),
                        };
                        window.paint_quad(fill(bar_rect, accent));
                    } else {
                        window.paint_quad(outline(
                            cursor.rect,
                            unfocused_accent,
                            BorderStyle::Solid,
                        ));
                    }
                }
                RenderedCursorShape::Beam => {
                    let bar_rect = Bounds {
                        origin: cursor.rect.origin,
                        size: size(px(CURSOR_BAR_THICKNESS_PX), cursor.rect.size.height),
                    };
                    window.paint_quad(fill(
                        bar_rect,
                        if el.options.focused {
                            accent
                        } else {
                            unfocused_accent
                        },
                    ));
                }
                RenderedCursorShape::Underline => {
                    let bar_h = px(CURSOR_BAR_THICKNESS_PX);
                    let bar_rect = Bounds {
                        origin: point(
                            cursor.rect.origin.x,
                            cursor.rect.origin.y + (cursor.rect.size.height - bar_h).max(px(0.0)),
                        ),
                        size: size(cursor.rect.size.width, bar_h),
                    };
                    window.paint_quad(fill(
                        bar_rect,
                        if el.options.focused {
                            accent
                        } else {
                            unfocused_accent
                        },
                    ));
                }
                RenderedCursorShape::HollowBlock => {
                    window.paint_quad(outline(cursor.rect, unfocused_accent, BorderStyle::Solid));
                }
            }
        }

        // 6. Pre-shaped monospace glyph runs.
        for (origin, shaped_line) in &prepaint.shaped_lines {
            let _ = shaped_line.paint(*origin, line_height, TextAlign::Left, None, window, cx);
        }

        // 7. Visual bell flash wash + subtle accent border.
        if el.options.visual_bell_active {
            window.paint_quad(fill(bounds, el.tokens.tint(el.tokens.accent_steel, 0.14)));
            window.paint_quad(outline(
                bounds,
                el.tokens.tint(el.tokens.accent_steel, 0.48),
                BorderStyle::Solid,
            ));
        }

        // 8. Thin rounded scrollbar thumb when scrollback history is available.
        if let Some(thumb) = prepaint.scrollbar_thumb {
            window.paint_quad(quad(
                thumb,
                Corners::all(px(SCROLLBAR_THUMB_WIDTH * 0.5)),
                el.tokens.tint(el.tokens.text_primary, 0.24),
                Edges::all(px(0.0)),
                transparent_black(),
                BorderStyle::Solid,
            ));
        }
    });
}

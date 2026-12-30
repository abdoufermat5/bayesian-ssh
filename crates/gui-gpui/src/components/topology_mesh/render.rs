//! GPU scene painting and color/label formatting helpers for the PQC mesh topology graph.

use bssh_gui_core::events::PqcBadge;
use bssh_gui_core::topology::NodeKind;
use gpui::{
    App, BorderStyle, Bounds, ContentMask, Corners, Edges, Pixels, Rgba, TextAlign, Window, point,
    px, quad, size,
};

use super::{MeshNodeItem, TopologyMeshElement, TopologyMeshPrepaint};
use crate::components::motion::lerp;
use crate::theme_bridge::{PaletteTokens, hex_alpha};

pub(super) fn paint_mesh(
    el: &TopologyMeshElement,
    bounds: Bounds<Pixels>,
    prepaint: &TopologyMeshPrepaint,
    window: &mut Window,
    cx: &mut App,
) {
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        // 1. Paint smooth cubic Bézier links, glowing packet beads, and wire labels.
        for edge in &prepaint.layout.edges {
            if let Some(path) = edge.path.clone() {
                window.paint_path(path, edge.stroke_color);
            }

            if let Some(bead_center) = edge.bead_center {
                let br = edge.bead_radius.as_f32();
                if edge.highlighted {
                    let halo_r = br + 3.0;
                    let halo_bounds = Bounds {
                        origin: point(
                            px(bead_center.x.as_f32() - halo_r),
                            px(bead_center.y.as_f32() - halo_r),
                        ),
                        size: size(px(halo_r * 2.0), px(halo_r * 2.0)),
                    };
                    window.paint_quad(quad(
                        halo_bounds,
                        Corners::all(px(halo_r)),
                        el.tokens.tint(edge.bead_color, 0.22),
                        Edges::all(px(0.0)),
                        gpui::transparent_black(),
                        BorderStyle::Solid,
                    ));
                }
                let bead_bounds = Bounds {
                    origin: point(
                        px(bead_center.x.as_f32() - br),
                        px(bead_center.y.as_f32() - br),
                    ),
                    size: size(px(br * 2.0), px(br * 2.0)),
                };
                window.paint_quad(quad(
                    bead_bounds,
                    Corners::all(px(br)),
                    edge.bead_color,
                    Edges::all(px(0.0)),
                    gpui::transparent_black(),
                    BorderStyle::Solid,
                ));
            }

            if let Some((label_origin, shaped)) = &edge.label {
                let _ = shaped.paint(*label_origin, px(13.0), TextAlign::Left, None, window, cx);
            }
        }

        // 2. Paint circular nodes (outer focus halo, dark circle fill, crisp ring, centered mono text).
        for node in &prepaint.layout.nodes {
            let r = node.radius.as_f32();
            let cx_f = node.center.x.as_f32();
            let cy_f = node.center.y.as_f32();

            if node.item.is_selected || node.item.is_hovered {
                let glow_t = if node.item.is_selected {
                    1.0
                } else {
                    el.hover_glow_t.max(0.12)
                };
                let halo_r = r + lerp(1.0, 5.5, glow_t);
                let halo_bounds = Bounds {
                    origin: point(px(cx_f - halo_r), px(cy_f - halo_r)),
                    size: size(px(halo_r * 2.0), px(halo_r * 2.0)),
                };
                window.paint_quad(quad(
                    halo_bounds,
                    Corners::all(px(halo_r)),
                    el.tokens.tint(node.ring_color, lerp(0.04, 0.16, glow_t)),
                    Edges::all(px(0.0)),
                    gpui::transparent_black(),
                    BorderStyle::Solid,
                ));
            }

            let node_bounds = Bounds {
                origin: point(px(cx_f - r), px(cy_f - r)),
                size: size(px(r * 2.0), px(r * 2.0)),
            };
            let border_style = if node.item.is_add_cta {
                BorderStyle::Dashed
            } else {
                BorderStyle::Solid
            };
            window.paint_quad(quad(
                node_bounds,
                Corners::all(px(r)),
                node.fill_color,
                Edges::all(node.ring_width),
                node.ring_color,
                border_style,
            ));

            // Live session indicator dot seated neatly on the top-right perimeter.
            if node.item.live_session_id.is_some() && node.item.kind != NodeKind::LocalWorkstation {
                let dot_r = 3.5f32;
                let dot_x = cx_f + r * 0.70 - dot_r;
                let dot_y = cy_f - r * 0.70 - dot_r;
                let dot_bounds = Bounds {
                    origin: point(px(dot_x), px(dot_y)),
                    size: size(px(dot_r * 2.0), px(dot_r * 2.0)),
                };
                window.paint_quad(quad(
                    dot_bounds,
                    Corners::all(px(dot_r)),
                    el.tokens.status_ok,
                    Edges::all(px(1.5)),
                    el.tokens.bg_base,
                    BorderStyle::Solid,
                ));
            }

            let label_w = node.shaped_label.width().as_f32();
            let label_h = 12.0f32;
            let label_origin = point(px(cx_f - label_w * 0.5), px(cy_f - label_h * 0.5));
            let _ = node.shaped_label.paint(
                label_origin,
                px(label_h),
                TextAlign::Left,
                None,
                window,
                cx,
            );

            if let Some(sub) = &node.sub_label {
                let sub_w = sub.width().as_f32();
                let sub_origin = point(px(cx_f - sub_w * 0.5), px(cy_f + r + 4.0));
                let _ = sub.paint(sub_origin, px(11.0), TextAlign::Left, None, window, cx);
            }

            // Suppress unused field warning while keeping semantic label_color inspectable.
            let _ = node.label_color;
        }

        // 3. Optional hover inspection caption & fleet overflow hint.
        if let Some((origin, shaped)) = &prepaint.layout.hover_caption {
            let _ = shaped.paint(*origin, px(12.0), TextAlign::Left, None, window, cx);
        }
        if let Some((origin, shaped)) = &prepaint.layout.overflow_badge {
            let _ = shaped.paint(*origin, px(12.0), TextAlign::Left, None, window, cx);
        }
    });
}

pub(super) fn format_wire_label(pqc: &PqcBadge, latency_ms: Option<u32>) -> String {
    format_wire_label_with_fallback(pqc, latency_ms, "SSH")
}

pub(super) fn format_wire_label_with_fallback(
    pqc: &PqcBadge,
    latency_ms: Option<u32>,
    unknown_fallback: &str,
) -> String {
    let suffix = match pqc {
        PqcBadge::PostQuantum { .. } => "PQ",
        PqcBadge::Classical { .. } => "CL!",
        PqcBadge::Unknown => unknown_fallback,
    };
    match latency_ms {
        Some(ms) if ms > 0 => format!("{ms}ms {suffix}"),
        _ => suffix.to_string(),
    }
}

pub(super) fn truncate_caption(label: &str, max_chars: usize) -> String {
    let trimmed = label.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let clipped: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{clipped}…")
    }
}

pub(super) fn edge_color(pqc: &PqcBadge, edge_idx: usize, tokens: &PaletteTokens) -> Rgba {
    match pqc {
        PqcBadge::PostQuantum { .. } => {
            if edge_idx % 2 == 1 {
                tokens.accent_sage
            } else {
                tokens.status_ok
            }
        }
        PqcBadge::Classical { .. } => tokens.ai_amber,
        PqcBadge::Unknown => tokens.accent_steel,
    }
}

pub(super) fn node_ring_color(item: &MeshNodeItem, idx: usize, tokens: &PaletteTokens) -> Rgba {
    if item.is_add_cta {
        return tokens.accent_sage;
    }
    match item.kind {
        NodeKind::LocalWorkstation => tokens.accent_steel,
        NodeKind::Bastion | NodeKind::CloudRelay => tokens.accent_sage,
        _ => match item.pqc {
            PqcBadge::PostQuantum { .. } => {
                if item.is_selected || idx == 2 {
                    tokens.accent_sage
                } else {
                    tokens.status_ok
                }
            }
            PqcBadge::Classical { .. } => tokens.ai_amber,
            PqcBadge::Unknown => tokens.accent_steel,
        },
    }
}

pub(super) fn node_fill_color(item: &MeshNodeItem, ring_col: Rgba, tokens: &PaletteTokens) -> Rgba {
    if tokens.is_light() {
        return tokens.bg_elevated;
    }
    if item.is_add_cta {
        return hex_alpha(0x10181D, 0.92);
    }
    match item.kind {
        NodeKind::LocalWorkstation => hex_alpha(0x0D1926, 0.96),
        NodeKind::Bastion | NodeKind::CloudRelay => hex_alpha(0x121820, 0.96),
        _ => match item.pqc {
            PqcBadge::PostQuantum { .. } => hex_alpha(0x121A1C, 0.96),
            PqcBadge::Classical { .. } => hex_alpha(0x1A1814, 0.96),
            PqcBadge::Unknown => tokens.tint(ring_col, 0.12),
        },
    }
}

/// Shortens long hostnames cleanly to fit inside the 42px Penpot circular nodes.
pub(super) fn shorten_node_label(label: &str) -> String {
    let trimmed = label.trim();
    if trimmed.chars().count() <= 7 {
        return trimmed.to_string();
    }
    // Strip common leading prefixes like "prod-" or "staging-" so "prod-api-01" -> "api-01".
    for prefix in ["prod-", "staging-", "stage-", "dev-", "k8s-"] {
        if let Some(rest) = trimmed.strip_prefix(prefix)
            && !rest.is_empty()
        {
            if rest.chars().count() <= 7 {
                return rest.to_string();
            }
            let truncated: String = rest.chars().take(6).collect();
            return format!("{truncated}…");
        }
    }
    let truncated: String = trimmed.chars().take(6).collect();
    format!("{truncated}…")
}

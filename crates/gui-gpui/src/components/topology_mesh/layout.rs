//! Three-tier circular mesh layout, edge routing, Bézier geometry, and label shaping.

use std::collections::HashSet;

use bssh_gui_core::events::PqcBadge;
use bssh_gui_core::topology::NodeKind;
use gpui::{
    Bounds, Font, FontStyle, FontWeight, PathBuilder, Pixels, Point, SharedString, TextRun, Window,
    point, px,
};

use super::render::{
    edge_color, format_wire_label, format_wire_label_with_fallback, node_fill_color,
    node_ring_color, truncate_caption,
};
use super::{MeshEdgeSpec, MeshLayout, PositionedEdge, PositionedNode, TopologyMeshElement};
use crate::theme_bridge::FONT_MONO;

pub(super) fn compute_layout(
    el: &TopologyMeshElement,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) -> MeshLayout {
    let w = bounds.size.width.as_f32().max(180.0);
    let h = bounds.size.height.as_f32().max(120.0);
    let ox = bounds.origin.x.as_f32();
    let oy = bounds.origin.y.as_f32();
    let scale = (w / 414.0).min(h / 248.0).clamp(0.76, 1.24);

    let is_empty_cta = el.nodes.len() == 2 && el.nodes[1].is_add_cta;
    let bastion_indices: Vec<usize> = el
        .nodes
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(_, n)| {
            !n.is_add_cta && matches!(n.kind, NodeKind::Bastion | NodeKind::CloudRelay)
        })
        .map(|(i, _)| i)
        .collect();
    let target_indices: Vec<usize> = el
        .nodes
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(_, n)| {
            !n.is_add_cta && !matches!(n.kind, NodeKind::Bastion | NodeKind::CloudRelay)
        })
        .map(|(i, _)| i)
        .collect();
    let has_three_tiers = !bastion_indices.is_empty() && !target_indices.is_empty();

    // Compute normalized (cx, cy, radius) for each node in bounds coordinates.
    let mut geom: Vec<(f32, f32, f32)> = vec![(0.0, 0.0, 22.0); el.nodes.len()];
    let pad_y = (h * 0.17).clamp(28.0, 44.0);

    if is_empty_cta {
        let r = (24.0 * scale).clamp(19.0, 30.0);
        geom[0] = (ox + w * 0.24, oy + h * 0.50, r);
        geom[1] = (ox + w * 0.76, oy + h * 0.50, r);
    } else if has_three_tiers {
        let r_local = (22.0 * scale).clamp(18.0, 27.0);
        let r_bastion = match bastion_indices.len() {
            1 => (28.0 * scale).clamp(22.0, 34.0),
            2 => (23.0 * scale).clamp(19.0, 28.0),
            _ => (20.0 * scale).clamp(17.0, 24.0),
        };
        let r_target = if target_indices.len() >= 5 {
            (18.5 * scale).clamp(15.5, 22.0)
        } else {
            (21.0 * scale).clamp(17.0, 26.0)
        };

        geom[0] = (ox + (w * 0.14).max(r_local + 12.0), oy + h * 0.50, r_local);

        let bx = ox + w * 0.49;
        for (slot, &idx) in bastion_indices.iter().enumerate() {
            let by = distribute_y(slot, bastion_indices.len(), oy + pad_y, oy + h - pad_y);
            geom[idx] = (bx, by, r_bastion);
        }

        let tx = ox + (w * 0.86).min(w - r_target - 12.0);
        for (slot, &idx) in target_indices.iter().enumerate() {
            let ty = distribute_y(slot, target_indices.len(), oy + pad_y, oy + h - pad_y);
            geom[idx] = (tx, ty, r_target);
        }
    } else {
        let r_local = (23.0 * scale).clamp(19.0, 28.0);
        let r_remote = (22.0 * scale).clamp(18.0, 27.0);
        geom[0] = (ox + (w * 0.20).max(r_local + 14.0), oy + h * 0.50, r_local);

        let rx = ox + (w * 0.78).min(w - r_remote - 14.0);
        let remote_count = el.nodes.len().saturating_sub(1);
        for slot in 0..remote_count {
            let idx = slot + 1;
            let ry = distribute_y(slot, remote_count, oy + pad_y, oy + h - pad_y);
            geom[idx] = (rx, ry, r_remote);
        }
    }

    // Build visible edge list honoring explicit topology edges with clean fallback routing.
    let mut edge_specs: Vec<MeshEdgeSpec> = Vec::new();
    if is_empty_cta {
        edge_specs.push(MeshEdgeSpec {
            from_idx: 0,
            to_idx: 1,
            pqc: PqcBadge::Unknown,
            latency_ms: None,
            is_local_link: true,
            is_dashed: true,
            label_below: false,
        });
    } else {
        let mut seen: HashSet<(usize, usize)> = HashSet::new();
        let mut has_incoming: HashSet<usize> = HashSet::new();

        for (from_id, to_id, pqc) in &el.raw_edges {
            let Some(fi) = el.nodes.iter().position(|n| &n.id == from_id) else {
                continue;
            };
            let Some(ti) = el.nodes.iter().position(|n| &n.id == to_id) else {
                continue;
            };
            if fi == ti || !seen.insert((fi, ti)) {
                continue;
            }
            has_incoming.insert(ti);
            edge_specs.push(MeshEdgeSpec {
                from_idx: fi,
                to_idx: ti,
                pqc: pqc.clone(),
                latency_ms: el.nodes[ti].latency_ms,
                is_local_link: fi == 0 && has_three_tiers,
                is_dashed: false,
                label_below: geom[ti].1 > geom[fi].1 + 24.0,
            });
        }

        if has_three_tiers {
            for &bi in &bastion_indices {
                if !has_incoming.contains(&bi) && seen.insert((0, bi)) {
                    has_incoming.insert(bi);
                    edge_specs.push(MeshEdgeSpec {
                        from_idx: 0,
                        to_idx: bi,
                        pqc: el.nodes[bi].pqc.clone(),
                        latency_ms: el.nodes[bi].latency_ms,
                        is_local_link: true,
                        is_dashed: false,
                        label_below: geom[bi].1 > geom[0].1 + 24.0,
                    });
                }
            }
            let primary_bastion = bastion_indices[0];
            for &ti in &target_indices {
                if !has_incoming.contains(&ti) && seen.insert((primary_bastion, ti)) {
                    edge_specs.push(MeshEdgeSpec {
                        from_idx: primary_bastion,
                        to_idx: ti,
                        pqc: el.nodes[ti].pqc.clone(),
                        latency_ms: el.nodes[ti].latency_ms,
                        is_local_link: false,
                        is_dashed: false,
                        label_below: geom[ti].1 > geom[primary_bastion].1 + 24.0,
                    });
                }
            }
        } else {
            for idx in 1..el.nodes.len() {
                if !has_incoming.contains(&idx) && seen.insert((0, idx)) {
                    edge_specs.push(MeshEdgeSpec {
                        from_idx: 0,
                        to_idx: idx,
                        pqc: el.nodes[idx].pqc.clone(),
                        latency_ms: el.nodes[idx].latency_ms,
                        is_local_link: false,
                        is_dashed: false,
                        label_below: geom[idx].1 > geom[0].1 + 24.0,
                    });
                }
            }
        }
    }

    let mono_font = Font {
        family: FONT_MONO.into(),
        weight: FontWeight::MEDIUM,
        style: FontStyle::Normal,
        ..Default::default()
    };
    let label_font_size = px((9.5 * scale).clamp(8.5, 11.0));

    // Build PositionedEdge GPU paths, packet beads, and telemetry labels.
    let mut positioned_edges = Vec::with_capacity(edge_specs.len());
    for (edge_idx, spec) in edge_specs.iter().enumerate() {
        let (sx, sy, sr) = geom[spec.from_idx];
        let (tx, ty, tr) = geom[spec.to_idx];
        let p0 = point(px(sx + sr), px(sy));
        let p3 = point(px(tx - tr), px(ty));
        let span_x = (p3.x.as_f32() - p0.x.as_f32()).max(20.0);

        // Direct `LOCAL -> Target` links in a 3-tier mesh arc cleanly around the bastion column
        // instead of slicing horizontally through the middle of the bastion circle.
        let bypasses_bastion = has_three_tiers
            && spec.from_idx == 0
            && !matches!(
                el.nodes[spec.to_idx].kind,
                NodeKind::Bastion | NodeKind::CloudRelay
            );
        let (c1, c2) = if bypasses_bastion {
            let bow_y = if ty >= oy + h * 0.5 {
                (oy + h - 14.0).max(ty + 18.0)
            } else {
                (oy + 14.0).min(ty - 18.0)
            };
            (
                point(px(p0.x.as_f32() + span_x * 0.36), px(bow_y)),
                point(px(p0.x.as_f32() + span_x * 0.68), px(bow_y)),
            )
        } else {
            (
                point(px(p0.x.as_f32() + span_x * 0.44), p0.y),
                point(px(p0.x.as_f32() + span_x * 0.50), p3.y),
            )
        };

        let highlighted = el.nodes[spec.from_idx].is_hovered
            || el.nodes[spec.to_idx].is_hovered
            || el.nodes[spec.to_idx].is_selected;

        let base_col = if spec.is_dashed {
            el.tokens.accent_sage
        } else if spec.is_local_link {
            el.tokens.accent_steel
        } else {
            edge_color(&spec.pqc, edge_idx, &el.tokens)
        };

        let stroke_w = if spec.is_dashed {
            1.75
        } else if highlighted {
            2.8
        } else if matches!(spec.pqc, PqcBadge::Classical { .. }) {
            2.0
        } else {
            2.4
        };

        let mut builder = PathBuilder::stroke(px(stroke_w));
        if spec.is_dashed {
            builder = builder.dash_array(&[px(5.0), px(5.0)]);
        }
        builder.move_to(p0);
        builder.cubic_bezier_to(p3, c1, c2);
        let path = builder.build().ok();

        let stroke_alpha = if spec.is_dashed {
            0.42
        } else if highlighted {
            0.78
        } else if el.tokens.is_light() {
            0.56
        } else {
            0.40
        };

        let bead_t = 0.54f32;
        let bead_pt = cubic_bezier_point(p0, c1, c2, p3, bead_t);
        let bead_center = (!spec.is_dashed).then_some(bead_pt);
        let bead_radius = px((if highlighted { 4.3 } else { 3.7 } * scale).clamp(3.0, 5.0));

        let wire_text = if spec.is_dashed {
            "click + Host to wire".to_string()
        } else if bypasses_bastion {
            format_wire_label_with_fallback(&spec.pqc, spec.latency_ms, "DIRECT")
        } else if matches!(
            el.nodes[spec.to_idx].kind,
            NodeKind::Bastion | NodeKind::CloudRelay
        ) {
            format_wire_label_with_fallback(&spec.pqc, spec.latency_ms, "JUMP")
        } else {
            format_wire_label(&spec.pqc, spec.latency_ms)
        };
        let text_col = if spec.is_dashed {
            el.tokens.text_muted
        } else {
            base_col
        };
        let run = TextRun {
            len: wire_text.len(),
            font: mono_font.clone(),
            color: text_col.into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window.text_system().shape_line(
            SharedString::from(wire_text),
            label_font_size,
            &[run],
            None,
        );
        let anchor_pt =
            cubic_bezier_point(p0, c1, c2, p3, if spec.is_local_link { 0.48 } else { 0.38 });
        let text_w = shaped.width().as_f32();
        let label_x = anchor_pt.x.as_f32() - text_w * 0.5;
        let label_y = if spec.label_below {
            anchor_pt.y.as_f32() + 6.0
        } else {
            anchor_pt.y.as_f32() - 17.0
        };

        positioned_edges.push(PositionedEdge {
            path,
            stroke_color: el.tokens.tint(base_col, stroke_alpha),
            bead_center,
            bead_radius,
            bead_color: base_col,
            highlighted,
            label: Some((point(px(label_x), px(label_y)), shaped)),
        });
    }

    // Build PositionedNode circle geometry and centered mono labels.
    let mut positioned_nodes = Vec::with_capacity(el.nodes.len());
    let mut hovered_info: Option<String> = None;

    for (idx, item) in el.nodes.iter().enumerate() {
        let (cx, cy, r) = geom[idx];
        let ring_col = node_ring_color(item, idx, &el.tokens);
        let fill_col = node_fill_color(item, ring_col, &el.tokens);

        let highlighted = item.is_selected || item.is_hovered;
        let ring_alpha = if item.is_selected {
            0.96
        } else if item.is_hovered {
            0.84
        } else if el.tokens.is_light() {
            0.68
        } else {
            0.48
        };
        let ring_w = if highlighted { 2.4 } else { 2.0 };
        let label_col = if item.is_selected
            || item.live_session_id.is_some()
            || (idx == 1 && !has_three_tiers && !item.is_add_cta)
        {
            el.tokens.text_primary
        } else {
            ring_col
        };

        let run = TextRun {
            len: item.short_label.len(),
            font: mono_font.clone(),
            color: label_col.into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped_label = window.text_system().shape_line(
            SharedString::from(item.short_label.clone()),
            label_font_size,
            &[run],
            None,
        );

        if item.is_hovered && !item.is_add_cta {
            let pqc_desc = match &item.pqc {
                PqcBadge::PostQuantum { algorithm } if !algorithm.is_empty() => algorithm.as_str(),
                PqcBadge::PostQuantum { .. } => "ML-KEM-768+X25519",
                PqcBadge::Classical { algorithm } if !algorithm.is_empty() => algorithm.as_str(),
                PqcBadge::Classical { .. } => "Classical KEX",
                PqcBadge::Unknown => "SSH",
            };
            hovered_info = Some(format!("{} · {} · {}", item.label, item.uri, pqc_desc));
        }

        // Show the real bastion alias/hostname beneath the Bastion circle when shortened.
        let sub_label = if matches!(item.kind, NodeKind::Bastion | NodeKind::CloudRelay)
            && !item.label.eq_ignore_ascii_case(&item.short_label)
        {
            let sub_text = truncate_caption(&item.label, 16);
            let sub_run = TextRun {
                len: sub_text.len(),
                font: mono_font.clone(),
                color: el.tokens.text_secondary.into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            Some(window.text_system().shape_line(
                SharedString::from(sub_text),
                px(9.0),
                &[sub_run],
                None,
            ))
        } else {
            None
        };

        positioned_nodes.push(PositionedNode {
            item: item.clone(),
            center: point(px(cx), px(cy)),
            radius: px(r),
            fill_color: fill_col,
            ring_color: el.tokens.tint(ring_col, ring_alpha),
            ring_width: px(ring_w),
            label_color: label_col,
            shaped_label,
            sub_label,
        });
    }

    let overflow_badge = (el.overflow_count > 0).then(|| {
        let text = format!("+{} more in Fleet", el.overflow_count);
        let run = TextRun {
            len: text.len(),
            font: mono_font.clone(),
            color: el.tokens.text_muted.into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped =
            window
                .text_system()
                .shape_line(SharedString::from(text), px(9.0), &[run], None);
        let bw = shaped.width().as_f32();
        (point(px(ox + w - bw - 14.0), px(oy + h - 16.0)), shaped)
    });

    let hover_caption = hovered_info.map(|caption| {
        let run = TextRun {
            len: caption.len(),
            font: mono_font,
            color: el.tokens.text_secondary.into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped =
            window
                .text_system()
                .shape_line(SharedString::from(caption), px(9.5), &[run], None);
        (point(px(ox + 16.0), px(oy + h - 16.0)), shaped)
    });

    MeshLayout {
        nodes: positioned_nodes,
        edges: positioned_edges,
        overflow_badge,
        hover_caption,
    }
}

fn distribute_y(slot: usize, count: usize, min_y: f32, max_y: f32) -> f32 {
    if count <= 1 {
        (min_y + max_y) * 0.5
    } else {
        let frac = slot as f32 / (count - 1) as f32;
        min_y + (max_y - min_y) * frac
    }
}

pub(super) fn cubic_bezier_point(
    p0: Point<Pixels>,
    p1: Point<Pixels>,
    p2: Point<Pixels>,
    p3: Point<Pixels>,
    t: f32,
) -> Point<Pixels> {
    let u = 1.0 - t;
    let uu = u * u;
    let uuu = uu * u;
    let tt = t * t;
    let ttt = tt * t;

    let x = uuu * p0.x.as_f32()
        + 3.0 * uu * t * p1.x.as_f32()
        + 3.0 * u * tt * p2.x.as_f32()
        + ttt * p3.x.as_f32();
    let y = uuu * p0.y.as_f32()
        + 3.0 * uu * t * p1.y.as_f32()
        + 3.0 * u * tt * p2.y.as_f32()
        + ttt * p3.y.as_f32();
    point(px(x), px(y))
}

//! GPU-accelerated Penpot `02.A` Live PQC Mesh Topology graph element (`gpui::Element`).
//!
//! Renders an organic circular spatial node graph with smooth cubic Bézier links
//! (`PathBuilder::stroke`), glowing packet bead indicators along active wires,
//! inline latency/PQC telemetry labels (`9ms PQ`, `28ms CL!`), and hover/click-to-connect
//! interaction — adapting smoothly to any live resized card dimensions.

use std::collections::HashSet;
use std::panic;

use bssh_gui_core::events::PqcBadge;
use bssh_gui_core::topology::{NodeKind, TopologyEdge, TopologyNode};
use gpui::{
    App, BorderStyle, Bounds, ContentMask, Corners, CursorStyle, DispatchPhase, Edges, Element,
    ElementId, Entity, Font, FontStyle, FontWeight, GlobalElementId, Hitbox, HitboxBehavior,
    InspectorElementId, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, Path, PathBuilder,
    Pixels, Point, Rgba, ShapedLine, SharedString, Style, TextAlign, TextRun, Window, point, px,
    quad, relative, size,
};
use uuid::Uuid;

use crate::app::BsshWorkspace;
use crate::components::motion::{ease_out_cubic, lerp};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, hex_alpha};

/// Immutable snapshot of a topology node passed into `TopologyMeshElement`.
#[derive(Clone, Debug)]
pub struct MeshNodeItem {
    pub id: String,
    pub label: String,
    pub short_label: String,
    pub uri: String,
    pub kind: NodeKind,
    pub pqc: PqcBadge,
    pub latency_ms: Option<u32>,
    pub fleet_id: Option<Uuid>,
    pub live_session_id: Option<Uuid>,
    pub is_selected: bool,
    pub is_hovered: bool,
    pub is_add_cta: bool,
}

/// Immutable snapshot of a directed wire between two visible mesh node indices.
#[derive(Clone, Debug)]
struct MeshEdgeSpec {
    from_idx: usize,
    to_idx: usize,
    pqc: PqcBadge,
    latency_ms: Option<u32>,
    is_local_link: bool,
    is_dashed: bool,
    label_below: bool,
}

/// Computed geometric layout of a single circular node inside the live canvas bounds.
struct PositionedNode {
    item: MeshNodeItem,
    center: Point<Pixels>,
    radius: Pixels,
    fill_color: Rgba,
    ring_color: Rgba,
    ring_width: Pixels,
    label_color: Rgba,
    shaped_label: ShapedLine,
    sub_label: Option<ShapedLine>,
}

/// Computed geometric layout of a curved cubic Bézier wire + packet bead + telemetry label.
struct PositionedEdge {
    path: Option<Path>,
    stroke_color: Rgba,
    bead_center: Option<Point<Pixels>>,
    bead_radius: Pixels,
    bead_color: Rgba,
    highlighted: bool,
    label: Option<(Point<Pixels>, ShapedLine)>,
}

/// Positioned caption label ready to paint in the mesh canvas.
type PositionedLabel = (Point<Pixels>, ShapedLine);

/// Computed visual geometry for the topology mesh inside the current bounds.
struct MeshLayout {
    nodes: Vec<PositionedNode>,
    edges: Vec<PositionedEdge>,
    overflow_badge: Option<PositionedLabel>,
    hover_caption: Option<PositionedLabel>,
}

/// Pre-computed GPU scene primitives produced during `Element::prepaint`.
pub struct TopologyMeshPrepaint {
    hitbox: Hitbox,
    nodes: Vec<PositionedNode>,
    edges: Vec<PositionedEdge>,
    overflow_badge: Option<PositionedLabel>,
    hover_caption: Option<PositionedLabel>,
}

/// Hardware-accelerated Penpot `02.A` circular PQC mesh topology graph.
pub struct TopologyMeshElement {
    nodes: Vec<MeshNodeItem>,
    raw_edges: Vec<(String, String, PqcBadge)>,
    tokens: PaletteTokens,
    workspace: Entity<BsshWorkspace>,
    overflow_count: usize,
    hover_glow_t: f32,
}

impl TopologyMeshElement {
    /// Builds a GPU topology mesh from live `AppCore` nodes, edges, and session state.
    pub fn from_workspace(
        ws: &BsshWorkspace,
        tokens: PaletteTokens,
        workspace: Entity<BsshWorkspace>,
    ) -> Self {
        let all_nodes = ws.core.topology.nodes();
        let all_edges = ws.core.topology.edges();
        let active_sessions = ws.core.sessions.list_sessions();

        let make_item = |node: &TopologyNode| -> MeshNodeItem {
            let live_session_id = active_sessions
                .iter()
                .find(|s| s.host_uri == node.uri || s.title == node.label)
                .map(|s| s.id);
            let fleet_id = Uuid::parse_str(&node.id).ok().or_else(|| {
                ws.core
                    .fleet
                    .iter()
                    .find(|f| f.host_uri == node.uri || f.name == node.label)
                    .map(|f| f.id)
            });
            let short_label = match node.kind {
                NodeKind::LocalWorkstation => "LOCAL".to_string(),
                NodeKind::Bastion => {
                    if node.label.len() <= 7 {
                        node.label.to_ascii_uppercase()
                    } else {
                        "BASTION".to_string()
                    }
                }
                _ => shorten_node_label(&node.label),
            };
            MeshNodeItem {
                id: node.id.clone(),
                label: node.label.clone(),
                short_label,
                uri: node.uri.clone(),
                kind: node.kind,
                pqc: node.pqc.clone(),
                latency_ms: node.latency_ms,
                fleet_id,
                live_session_id,
                is_selected: ws.selected_topology_node.as_deref() == Some(node.id.as_str()),
                is_hovered: ws.hovered_topology_node.as_deref() == Some(node.id.as_str()),
                is_add_cta: false,
            }
        };

        let local_item = all_nodes
            .iter()
            .find(|n| n.kind == NodeKind::LocalWorkstation)
            .map(make_item)
            .unwrap_or_else(|| MeshNodeItem {
                id: "local".to_string(),
                label: "workstation".to_string(),
                short_label: "LOCAL".to_string(),
                uri: "local://shell".to_string(),
                kind: NodeKind::LocalWorkstation,
                pqc: PqcBadge::PostQuantum {
                    algorithm: "mlkem768x25519-sha256".to_string(),
                },
                latency_ms: Some(0),
                fleet_id: None,
                live_session_id: active_sessions
                    .iter()
                    .find(|s| s.host_uri.starts_with("local://"))
                    .map(|s| s.id),
                is_selected: ws.selected_topology_node.as_deref() == Some("local"),
                is_hovered: ws.hovered_topology_node.as_deref() == Some("local"),
                is_add_cta: false,
            });

        let remote_nodes: Vec<&TopologyNode> = all_nodes
            .iter()
            .filter(|n| n.kind != NodeKind::LocalWorkstation)
            .collect();

        let mut visible_nodes = Vec::new();
        visible_nodes.push(local_item);

        let mut overflow_count = 0usize;

        if remote_nodes.is_empty() {
            visible_nodes.push(MeshNodeItem {
                id: "__add_host__".to_string(),
                label: "Add First Host".to_string(),
                short_label: "+ Host".to_string(),
                uri: "Click to add SSH connection".to_string(),
                kind: NodeKind::SshHost,
                pqc: PqcBadge::Unknown,
                latency_ms: None,
                fleet_id: None,
                live_session_id: None,
                is_selected: false,
                is_hovered: ws.hovered_topology_node.as_deref() == Some("__add_host__"),
                is_add_cta: true,
            });
        } else {
            let mut bastions: Vec<&TopologyNode> = remote_nodes
                .iter()
                .copied()
                .filter(|n| matches!(n.kind, NodeKind::Bastion | NodeKind::CloudRelay))
                .collect();
            let mut targets: Vec<&TopologyNode> = remote_nodes
                .iter()
                .copied()
                .filter(|n| !matches!(n.kind, NodeKind::Bastion | NodeKind::CloudRelay))
                .collect();

            const MAX_BASTIONS: usize = 3;
            const MAX_TARGETS: usize = 6;

            if !bastions.is_empty() && !targets.is_empty() {
                // Prioritize bastions that actually route the most targets (or have active sessions).
                bastions.sort_by_key(|b| {
                    let routed = all_edges.iter().filter(|e| e.from == b.id).count();
                    let active = active_sessions
                        .iter()
                        .any(|s| s.host_uri == b.uri || s.title == b.label);
                    (std::cmp::Reverse(active), std::cmp::Reverse(routed))
                });

                overflow_count += bastions.len().saturating_sub(MAX_BASTIONS);
                let chosen_bastions: Vec<&TopologyNode> =
                    bastions.into_iter().take(MAX_BASTIONS).collect();
                let visible_bastion_ids: HashSet<&str> =
                    chosen_bastions.iter().map(|b| b.id.as_str()).collect();

                // Prioritize targets that are live OR routed through a visible bastion,
                // so hosts behind a bastion are never hidden behind direct hosts.
                targets.sort_by_key(|t| {
                    let active = active_sessions
                        .iter()
                        .any(|s| s.host_uri == t.uri || s.title == t.label);
                    let bastion_slot = all_edges
                        .iter()
                        .find(|e| e.to == t.id && visible_bastion_ids.contains(e.from.as_str()))
                        .and_then(|e| chosen_bastions.iter().position(|b| b.id == e.from));
                    (
                        std::cmp::Reverse(active),
                        bastion_slot.is_none(),
                        bastion_slot.unwrap_or(usize::MAX),
                    )
                });

                overflow_count += targets.len().saturating_sub(MAX_TARGETS);
                for b in chosen_bastions {
                    visible_nodes.push(make_item(b));
                }
                for t in targets.into_iter().take(MAX_TARGETS) {
                    visible_nodes.push(make_item(t));
                }
            } else {
                overflow_count += remote_nodes.len().saturating_sub(MAX_TARGETS);
                for r in remote_nodes.into_iter().take(MAX_TARGETS) {
                    visible_nodes.push(make_item(r));
                }
            }
        }

        let raw_edges = all_edges
            .iter()
            .map(|e: &TopologyEdge| (e.from.clone(), e.to.clone(), e.pqc.clone()))
            .collect();

        Self {
            nodes: visible_nodes,
            raw_edges,
            tokens,
            workspace,
            overflow_count,
            hover_glow_t: ease_out_cubic(ws.motion.topology_hover.value),
        }
    }

    fn compute_layout(&self, bounds: Bounds<Pixels>, window: &mut Window) -> MeshLayout {
        let w = bounds.size.width.as_f32().max(180.0);
        let h = bounds.size.height.as_f32().max(120.0);
        let ox = bounds.origin.x.as_f32();
        let oy = bounds.origin.y.as_f32();
        let scale = (w / 414.0).min(h / 248.0).clamp(0.76, 1.24);

        let is_empty_cta = self.nodes.len() == 2 && self.nodes[1].is_add_cta;
        let bastion_indices: Vec<usize> = self
            .nodes
            .iter()
            .enumerate()
            .skip(1)
            .filter(|(_, n)| {
                !n.is_add_cta && matches!(n.kind, NodeKind::Bastion | NodeKind::CloudRelay)
            })
            .map(|(i, _)| i)
            .collect();
        let target_indices: Vec<usize> = self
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
        let mut geom: Vec<(f32, f32, f32)> = vec![(0.0, 0.0, 22.0); self.nodes.len()];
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
            let remote_count = self.nodes.len().saturating_sub(1);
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

            for (from_id, to_id, pqc) in &self.raw_edges {
                let Some(fi) = self.nodes.iter().position(|n| &n.id == from_id) else {
                    continue;
                };
                let Some(ti) = self.nodes.iter().position(|n| &n.id == to_id) else {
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
                    latency_ms: self.nodes[ti].latency_ms,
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
                            pqc: self.nodes[bi].pqc.clone(),
                            latency_ms: self.nodes[bi].latency_ms,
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
                            pqc: self.nodes[ti].pqc.clone(),
                            latency_ms: self.nodes[ti].latency_ms,
                            is_local_link: false,
                            is_dashed: false,
                            label_below: geom[ti].1 > geom[primary_bastion].1 + 24.0,
                        });
                    }
                }
            } else {
                for idx in 1..self.nodes.len() {
                    if !has_incoming.contains(&idx) && seen.insert((0, idx)) {
                        edge_specs.push(MeshEdgeSpec {
                            from_idx: 0,
                            to_idx: idx,
                            pqc: self.nodes[idx].pqc.clone(),
                            latency_ms: self.nodes[idx].latency_ms,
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
                    self.nodes[spec.to_idx].kind,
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

            let highlighted = self.nodes[spec.from_idx].is_hovered
                || self.nodes[spec.to_idx].is_hovered
                || self.nodes[spec.to_idx].is_selected;

            let base_col = if spec.is_dashed {
                self.tokens.accent_sage
            } else if spec.is_local_link {
                self.tokens.accent_steel
            } else {
                edge_color(&spec.pqc, edge_idx, &self.tokens)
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
            } else if self.tokens.is_light() {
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
                self.nodes[spec.to_idx].kind,
                NodeKind::Bastion | NodeKind::CloudRelay
            ) {
                format_wire_label_with_fallback(&spec.pqc, spec.latency_ms, "JUMP")
            } else {
                format_wire_label(&spec.pqc, spec.latency_ms)
            };
            let text_col = if spec.is_dashed {
                self.tokens.text_muted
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
                stroke_color: self.tokens.tint(base_col, stroke_alpha),
                bead_center,
                bead_radius,
                bead_color: base_col,
                highlighted,
                label: Some((point(px(label_x), px(label_y)), shaped)),
            });
        }

        // Build PositionedNode circle geometry and centered mono labels.
        let mut positioned_nodes = Vec::with_capacity(self.nodes.len());
        let mut hovered_info: Option<String> = None;

        for (idx, item) in self.nodes.iter().enumerate() {
            let (cx, cy, r) = geom[idx];
            let ring_col = node_ring_color(item, idx, &self.tokens);
            let fill_col = node_fill_color(item, ring_col, &self.tokens);

            let highlighted = item.is_selected || item.is_hovered;
            let ring_alpha = if item.is_selected {
                0.96
            } else if item.is_hovered {
                0.84
            } else if self.tokens.is_light() {
                0.68
            } else {
                0.48
            };
            let ring_w = if highlighted { 2.4 } else { 2.0 };
            let label_col = if item.is_selected
                || item.live_session_id.is_some()
                || (idx == 1 && !has_three_tiers && !item.is_add_cta)
            {
                self.tokens.text_primary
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
                    PqcBadge::PostQuantum { algorithm } if !algorithm.is_empty() => {
                        algorithm.as_str()
                    }
                    PqcBadge::PostQuantum { .. } => "ML-KEM-768+X25519",
                    PqcBadge::Classical { algorithm } if !algorithm.is_empty() => {
                        algorithm.as_str()
                    }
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
                    color: self.tokens.text_secondary.into(),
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
                ring_color: self.tokens.tint(ring_col, ring_alpha),
                ring_width: px(ring_w),
                label_color: label_col,
                shaped_label,
                sub_label,
            });
        }

        let overflow_badge = (self.overflow_count > 0).then(|| {
            let text = format!("+{} more in Fleet", self.overflow_count);
            let run = TextRun {
                len: text.len(),
                font: mono_font.clone(),
                color: self.tokens.text_muted.into(),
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
                color: self.tokens.text_secondary.into(),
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
}

impl Element for TopologyMeshElement {
    type RequestLayoutState = ();
    type PrepaintState = TopologyMeshPrepaint;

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
            min_size: size(px(0.0).into(), px(110.0).into()),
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
        let layout = self.compute_layout(bounds, window);
        tracing::debug!(
            target: "bssh_perf",
            prepaint_ms = format_args!("{:.2}", t_prepaint.elapsed().as_secs_f64() * 1000.0),
            nodes = layout.nodes.len(),
            edges = layout.edges.len(),
            "TopologyMeshElement::prepaint"
        );
        TopologyMeshPrepaint {
            hitbox,
            nodes: layout.nodes,
            edges: layout.edges,
            overflow_badge: layout.overflow_badge,
            hover_caption: layout.hover_caption,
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
        // Set pointer cursor when hovering any node circle.
        let any_hovered = prepaint.nodes.iter().any(|n| n.item.is_hovered);
        if any_hovered {
            window.set_cursor_style(CursorStyle::PointingHand, &prepaint.hitbox);
        }

        // Snapshot hit targets for mouse move & click callbacks.
        let hit_targets: Vec<(Point<Pixels>, f32, MeshNodeItem)> = prepaint
            .nodes
            .iter()
            .map(|n| (n.center, n.radius.as_f32() + 4.0, n.item.clone()))
            .collect();

        // Hover tracking across circle nodes.
        let move_hitbox = prepaint.hitbox.clone();
        let move_targets = hit_targets.clone();
        let move_ws = self.workspace.clone();
        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let hovered_id = if bounds.contains(&ev.position)
                && move_hitbox.is_hovered_at(ev.position, window)
            {
                hit_test_node(&move_targets, ev.position).map(|n| n.id.clone())
            } else {
                None
            };
            move_ws.update(cx, |ws, cx| {
                if ws.hovered_topology_node != hovered_id {
                    ws.motion
                        .topology_hover
                        .set_target(if hovered_id.is_some() { 1.0 } else { 0.0 });
                    ws.hovered_topology_node = hovered_id;
                    ws.wake_animations();
                    cx.notify();
                }
            });
        });

        // Click-to-connect / focus on circle nodes.
        let down_hitbox = prepaint.hitbox.clone();
        let down_ws = self.workspace.clone();
        window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble
                || ev.button != MouseButton::Left
                || !bounds.contains(&ev.position)
                || !down_hitbox.is_hovered_at(ev.position, window)
            {
                return;
            }
            let Some(node) = hit_test_node(&hit_targets, ev.position).cloned() else {
                return;
            };
            down_ws.update(cx, |ws, cx| {
                if node.is_add_cta {
                    ws.open_add_host_modal();
                    cx.notify();
                    return;
                }
                ws.selected_topology_node = Some(node.id.clone());
                if node.kind == NodeKind::LocalWorkstation {
                    if let Some(sid) = node.live_session_id {
                        ws.core.set_active_session(sid);
                        window.focus(&ws.focus_handle, cx);
                    } else if let Ok(sid) = ws.core.spawn_local_shell("shell") {
                        ws.core.set_active_session(sid);
                        window.focus(&ws.focus_handle, cx);
                    }
                } else if let Some(fid) = node.fleet_id {
                    match ws.core.connect_fleet_item(fid) {
                        Ok(_) => {
                            window.focus(&ws.focus_handle, cx);
                            ws.push_toast(format!("Connected to {}", node.label));
                        }
                        Err(err) => {
                            ws.push_toast(format!("Connect failed ({}): {err}", node.label));
                        }
                    }
                } else if let Some(sid) = node.live_session_id {
                    ws.core.set_active_session(sid);
                    window.focus(&ws.focus_handle, cx);
                    ws.push_toast(format!("Focused session {}", node.label));
                } else {
                    ws.push_toast(format!("Hop node: {} ({})", node.label, node.uri));
                }
                cx.notify();
            });
        });

        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            // 1. Paint smooth cubic Bézier links, glowing packet beads, and wire labels.
            for edge in &prepaint.edges {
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
                            self.tokens.tint(edge.bead_color, 0.22),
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
                    let _ =
                        shaped.paint(*label_origin, px(13.0), TextAlign::Left, None, window, cx);
                }
            }

            // 2. Paint circular nodes (outer focus halo, dark circle fill, crisp ring, centered mono text).
            for node in &prepaint.nodes {
                let r = node.radius.as_f32();
                let cx_f = node.center.x.as_f32();
                let cy_f = node.center.y.as_f32();

                if node.item.is_selected || node.item.is_hovered {
                    let glow_t = if node.item.is_selected {
                        1.0
                    } else {
                        self.hover_glow_t.max(0.12)
                    };
                    let halo_r = r + lerp(1.0, 5.5, glow_t);
                    let halo_bounds = Bounds {
                        origin: point(px(cx_f - halo_r), px(cy_f - halo_r)),
                        size: size(px(halo_r * 2.0), px(halo_r * 2.0)),
                    };
                    window.paint_quad(quad(
                        halo_bounds,
                        Corners::all(px(halo_r)),
                        self.tokens.tint(node.ring_color, lerp(0.04, 0.16, glow_t)),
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
                if node.item.live_session_id.is_some()
                    && node.item.kind != NodeKind::LocalWorkstation
                {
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
                        self.tokens.status_ok,
                        Edges::all(px(1.5)),
                        self.tokens.bg_base,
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
            if let Some((origin, shaped)) = &prepaint.hover_caption {
                let _ = shaped.paint(*origin, px(12.0), TextAlign::Left, None, window, cx);
            }
            if let Some((origin, shaped)) = &prepaint.overflow_badge {
                let _ = shaped.paint(*origin, px(12.0), TextAlign::Left, None, window, cx);
            }
        });
    }
}

fn hit_test_node(
    targets: &[(Point<Pixels>, f32, MeshNodeItem)],
    pos: Point<Pixels>,
) -> Option<&MeshNodeItem> {
    targets.iter().find_map(|(center, radius, item)| {
        let dx = (pos.x - center.x).as_f32();
        let dy = (pos.y - center.y).as_f32();
        (dx * dx + dy * dy <= radius * radius).then_some(item)
    })
}

fn distribute_y(slot: usize, count: usize, min_y: f32, max_y: f32) -> f32 {
    if count <= 1 {
        (min_y + max_y) * 0.5
    } else {
        let frac = slot as f32 / (count - 1) as f32;
        min_y + (max_y - min_y) * frac
    }
}

fn cubic_bezier_point(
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

fn format_wire_label(pqc: &PqcBadge, latency_ms: Option<u32>) -> String {
    format_wire_label_with_fallback(pqc, latency_ms, "SSH")
}

fn format_wire_label_with_fallback(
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

fn truncate_caption(label: &str, max_chars: usize) -> String {
    let trimmed = label.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let clipped: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{clipped}…")
    }
}

fn edge_color(pqc: &PqcBadge, edge_idx: usize, tokens: &PaletteTokens) -> Rgba {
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

fn node_ring_color(item: &MeshNodeItem, idx: usize, tokens: &PaletteTokens) -> Rgba {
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

fn node_fill_color(item: &MeshNodeItem, ring_col: Rgba, tokens: &PaletteTokens) -> Rgba {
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
fn shorten_node_label(label: &str) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shorten_node_label_preserves_short_and_compacts_prefixes() {
        assert_eq!(shorten_node_label("api-01"), "api-01");
        assert_eq!(shorten_node_label("db-eu"), "db-eu");
        assert_eq!(shorten_node_label("prod-api-01"), "api-01");
        assert_eq!(shorten_node_label("staging-web-02"), "web-02");
        assert_eq!(shorten_node_label("very-long-hostname"), "very-l…");
    }

    #[test]
    fn cubic_bezier_endpoints_and_midpoint_are_exact() {
        let p0 = point(px(0.0), px(0.0));
        let p1 = point(px(50.0), px(0.0));
        let p2 = point(px(50.0), px(100.0));
        let p3 = point(px(100.0), px(100.0));

        let start = cubic_bezier_point(p0, p1, p2, p3, 0.0);
        let mid = cubic_bezier_point(p0, p1, p2, p3, 0.5);
        let end = cubic_bezier_point(p0, p1, p2, p3, 1.0);

        assert!((start.x.as_f32() - 0.0).abs() < 1e-4);
        assert!((mid.x.as_f32() - 50.0).abs() < 1e-4);
        assert!((mid.y.as_f32() - 50.0).abs() < 1e-4);
        assert!((end.x.as_f32() - 100.0).abs() < 1e-4);
        assert!((end.y.as_f32() - 100.0).abs() < 1e-4);
    }

    #[test]
    fn format_wire_label_formats_latency_and_pqc_states() {
        let pq = PqcBadge::PostQuantum {
            algorithm: "mlkem768".into(),
        };
        let cl = PqcBadge::Classical {
            algorithm: "curve25519".into(),
        };
        assert_eq!(format_wire_label(&pq, Some(11)), "11ms PQ");
        assert_eq!(format_wire_label(&cl, Some(28)), "28ms CL!");
        assert_eq!(format_wire_label(&pq, None), "PQ");
        assert_eq!(format_wire_label(&PqcBadge::Unknown, Some(0)), "SSH");
    }
}

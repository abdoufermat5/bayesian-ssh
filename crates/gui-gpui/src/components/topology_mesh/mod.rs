//! GPU-accelerated Penpot `02.A` Live PQC Mesh Topology graph element (`gpui::Element`).
//!
//! Renders an organic circular spatial node graph with smooth cubic Bézier links
//! (`PathBuilder::stroke`), glowing packet bead indicators along active wires,
//! inline latency/PQC telemetry labels (`9ms PQ`, `28ms CL!`), and hover/click-to-connect
//! interaction — adapting smoothly to any live resized card dimensions.

mod interactions;
mod layout;
mod render;

use std::collections::HashSet;
use std::panic;

use bssh_gui_core::events::PqcBadge;
use bssh_gui_core::topology::{NodeKind, TopologyEdge, TopologyNode};
use gpui::{
    App, Bounds, Element, ElementId, Entity, GlobalElementId, Hitbox, HitboxBehavior,
    InspectorElementId, LayoutId, Pixels, Point, Rgba, ShapedLine, Style, Window, px, relative,
    size,
};
use uuid::Uuid;

use self::interactions::register_interactions;
use self::layout::compute_layout;
use self::render::{paint_mesh, shorten_node_label};
use crate::app::BsshWorkspace;
use crate::components::motion::ease_out_cubic;
use crate::theme_bridge::PaletteTokens;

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
pub(super) struct MeshEdgeSpec {
    pub(super) from_idx: usize,
    pub(super) to_idx: usize,
    pub(super) pqc: PqcBadge,
    pub(super) latency_ms: Option<u32>,
    pub(super) is_local_link: bool,
    pub(super) is_dashed: bool,
    pub(super) label_below: bool,
}

/// Computed geometric layout of a single circular node inside the live canvas bounds.
pub(super) struct PositionedNode {
    pub(super) item: MeshNodeItem,
    pub(super) center: Point<Pixels>,
    pub(super) radius: Pixels,
    pub(super) fill_color: Rgba,
    pub(super) ring_color: Rgba,
    pub(super) ring_width: Pixels,
    pub(super) label_color: Rgba,
    pub(super) shaped_label: ShapedLine,
    pub(super) sub_label: Option<ShapedLine>,
}

/// Computed geometric layout of a curved cubic Bézier wire + packet bead + telemetry label.
pub(super) struct PositionedEdge {
    pub(super) path: Option<gpui::Path>,
    pub(super) stroke_color: Rgba,
    pub(super) bead_center: Option<Point<Pixels>>,
    pub(super) bead_radius: Pixels,
    pub(super) bead_color: Rgba,
    pub(super) highlighted: bool,
    pub(super) label: Option<(Point<Pixels>, ShapedLine)>,
}

/// Positioned caption label ready to paint in the mesh canvas.
pub(super) type PositionedLabel = (Point<Pixels>, ShapedLine);

/// Computed visual geometry for the topology mesh inside the current bounds.
pub(super) struct MeshLayout {
    pub(super) nodes: Vec<PositionedNode>,
    pub(super) edges: Vec<PositionedEdge>,
    pub(super) overflow_badge: Option<PositionedLabel>,
    pub(super) hover_caption: Option<PositionedLabel>,
}

/// Pre-computed GPU scene primitives produced during `Element::prepaint`.
pub struct TopologyMeshPrepaint {
    pub(super) hitbox: Hitbox,
    pub(super) nodes: Vec<PositionedNode>,
    pub(super) edges: Vec<PositionedEdge>,
    pub(super) overflow_badge: Option<PositionedLabel>,
    pub(super) hover_caption: Option<PositionedLabel>,
}

/// Hardware-accelerated Penpot `02.A` circular PQC mesh topology graph.
pub struct TopologyMeshElement {
    pub(super) nodes: Vec<MeshNodeItem>,
    pub(super) raw_edges: Vec<(String, String, PqcBadge)>,
    pub(super) tokens: PaletteTokens,
    pub(super) workspace: Entity<BsshWorkspace>,
    pub(super) overflow_count: usize,
    pub(super) hover_glow_t: f32,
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
        let layout = compute_layout(self, bounds, window);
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
        register_interactions(self, bounds, prepaint, window);
        paint_mesh(self, bounds, prepaint, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use gpui::{point, px};

    use super::layout::cubic_bezier_point;
    use super::render::{format_wire_label, shorten_node_label};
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

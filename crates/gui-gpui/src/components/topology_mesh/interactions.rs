//! Node hover tracking, cursor feedback, click-to-connect, and circular hit-testing.

use bssh_gui_core::topology::NodeKind;
use gpui::{
    Bounds, CursorStyle, DispatchPhase, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point,
    Window,
};

use super::{MeshNodeItem, TopologyMeshElement, TopologyMeshPrepaint};

pub(super) fn register_interactions(
    el: &TopologyMeshElement,
    bounds: Bounds<Pixels>,
    prepaint: &TopologyMeshPrepaint,
    window: &mut Window,
) {
    // Set pointer cursor when hovering any node circle.
    let any_hovered = prepaint.layout.nodes.iter().any(|n| n.item.is_hovered);
    if any_hovered {
        window.set_cursor_style(CursorStyle::PointingHand, &prepaint.hitbox);
    }

    // Snapshot hit targets for mouse move & click callbacks.
    let hit_targets: Vec<(Point<Pixels>, f32, MeshNodeItem)> = prepaint
        .layout
        .nodes
        .iter()
        .map(|n| (n.center, n.radius.as_f32() + 4.0, n.item.clone()))
        .collect();

    // Hover tracking across circle nodes.
    let move_hitbox = prepaint.hitbox.clone();
    let move_targets = hit_targets.clone();
    let move_ws = el.workspace.clone();
    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble {
            return;
        }
        let hovered_id =
            if bounds.contains(&ev.position) && move_hitbox.is_hovered_at(ev.position, window) {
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
    let down_ws = el.workspace.clone();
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

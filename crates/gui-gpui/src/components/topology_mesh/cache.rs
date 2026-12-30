//! O(1) layout memoization cache for `TopologyMeshElement`.
//!
//! Live terminal output in Mission Control (`Canvas`) triggers frequent workspace renders.
//! Caching the computed `MeshLayout` (including Bézier `Path`s and shaped text runs) keyed by
//! bounds geometry, topology data fingerprint, hover/selection state, and theme colors avoids
//! rebuilding the mesh graph when only terminal rows changed.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use bssh_gui_core::events::PqcBadge;
use bssh_gui_core::topology::NodeKind;
use gpui::{Bounds, Pixels, Rgba, Window};

use super::layout::compute_layout;
use super::{MeshLayout, TopologyMeshElement};
use crate::theme_bridge::PaletteTokens;

const MAX_CACHED_MESH_LAYOUTS: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct MeshLayoutCacheKey {
    x_bits: u32,
    y_bits: u32,
    w_bits: u32,
    h_bits: u32,
    data_hash: u64,
    theme_hash: u64,
    hover_id: Option<String>,
    selected_id: Option<String>,
}

#[derive(Default)]
struct MeshLayoutCache {
    tick: u64,
    entries: HashMap<MeshLayoutCacheKey, (u64, Arc<MeshLayout>)>,
}

thread_local! {
    static TOPOLOGY_MESH_CACHE: RefCell<MeshLayoutCache> =
        RefCell::new(MeshLayoutCache::default());
}

#[inline]
fn fnv_u64(mut h: u64, word: u64) -> u64 {
    const FNV_PRIME: u64 = 0x0100_0000_01b3;
    h = (h ^ word).wrapping_mul(FNV_PRIME);
    h
}

#[inline]
fn fnv_str(mut h: u64, s: &str) -> u64 {
    const FNV_PRIME: u64 = 0x0100_0000_01b3;
    h = fnv_u64(h, s.len() as u64);
    for &b in s.as_bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(FNV_PRIME);
    }
    h
}

#[inline]
fn fnv_rgba(mut h: u64, c: Rgba) -> u64 {
    h = fnv_u64(
        h,
        (u64::from(c.r.to_bits()) << 32) | u64::from(c.g.to_bits()),
    );
    fnv_u64(
        h,
        (u64::from(c.b.to_bits()) << 32) | u64::from(c.a.to_bits()),
    )
}

fn hash_pqc(h: u64, pqc: &PqcBadge) -> u64 {
    match pqc {
        PqcBadge::PostQuantum { algorithm } => fnv_str(fnv_u64(h, 1), algorithm),
        PqcBadge::Classical { algorithm } => fnv_str(fnv_u64(h, 2), algorithm),
        PqcBadge::Unknown => fnv_u64(h, 3),
    }
}

fn hash_theme(tokens: &PaletteTokens) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    h = fnv_rgba(h, tokens.bg_base);
    h = fnv_rgba(h, tokens.bg_surface);
    h = fnv_rgba(h, tokens.bg_elevated);
    h = fnv_rgba(h, tokens.border_subtle);
    h = fnv_rgba(h, tokens.text_primary);
    h = fnv_rgba(h, tokens.text_secondary);
    h = fnv_rgba(h, tokens.text_muted);
    h = fnv_rgba(h, tokens.accent_sage);
    h = fnv_rgba(h, tokens.accent_steel);
    h = fnv_rgba(h, tokens.status_ok);
    fnv_rgba(h, tokens.ai_amber)
}

fn hash_mesh_data(el: &TopologyMeshElement) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    h = fnv_u64(h, el.overflow_count as u64);
    h = fnv_u64(h, el.nodes.len() as u64);
    for node in &el.nodes {
        h = fnv_str(h, &node.id);
        h = fnv_str(h, &node.label);
        h = fnv_str(h, &node.short_label);
        h = fnv_str(h, &node.uri);
        let kind_tag = match node.kind {
            NodeKind::LocalWorkstation => 0u64,
            NodeKind::Bastion => 1,
            NodeKind::SshHost => 2,
            NodeKind::ProxmoxNode => 3,
            NodeKind::ProxmoxLxc => 4,
            NodeKind::ProxmoxVm => 5,
            NodeKind::VmwareHost => 6,
            NodeKind::VmwareVm => 7,
            NodeKind::K8sCluster => 8,
            NodeKind::K8sPod => 9,
            NodeKind::DockerContainer => 10,
            NodeKind::CloudRelay => 11,
        };
        h = fnv_u64(h, kind_tag);
        h = hash_pqc(h, &node.pqc);
        h = fnv_u64(h, node.latency_ms.map_or(u64::MAX, u64::from));
        h = fnv_u64(h, u64::from(node.live_session_id.is_some()));
        h = fnv_u64(h, u64::from(node.is_add_cta));
    }
    h = fnv_u64(h, el.raw_edges.len() as u64);
    for (from, to, pqc) in &el.raw_edges {
        h = fnv_str(h, from);
        h = fnv_str(h, to);
        h = hash_pqc(h, pqc);
    }
    h
}

pub(super) fn compute_or_reuse_layout(
    el: &TopologyMeshElement,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) -> (Arc<MeshLayout>, bool) {
    let hover_id = el.nodes.iter().find(|n| n.is_hovered).map(|n| n.id.clone());
    let selected_id = el
        .nodes
        .iter()
        .find(|n| n.is_selected)
        .map(|n| n.id.clone());

    let key = MeshLayoutCacheKey {
        x_bits: bounds.origin.x.as_f32().to_bits(),
        y_bits: bounds.origin.y.as_f32().to_bits(),
        w_bits: bounds.size.width.as_f32().to_bits(),
        h_bits: bounds.size.height.as_f32().to_bits(),
        data_hash: hash_mesh_data(el),
        theme_hash: hash_theme(&el.tokens),
        hover_id,
        selected_id,
    };

    TOPOLOGY_MESH_CACHE.with(|cache| {
        let mut cache_ref = cache.borrow_mut();
        cache_ref.tick = cache_ref.tick.wrapping_add(1);
        let tick = cache_ref.tick;
        if let Some((last_used, layout)) = cache_ref.entries.get_mut(&key) {
            *last_used = tick;
            return (Arc::clone(layout), true);
        }

        let built = Arc::new(compute_layout(el, bounds, window));
        if cache_ref.entries.len() >= MAX_CACHED_MESH_LAYOUTS
            && let Some(oldest) = cache_ref
                .entries
                .iter()
                .min_by_key(|(_, (used, _))| *used)
                .map(|(k, _)| k.clone())
        {
            cache_ref.entries.remove(&oldest);
        }
        cache_ref.entries.insert(key, (tick, Arc::clone(&built)));
        (built, false)
    })
}

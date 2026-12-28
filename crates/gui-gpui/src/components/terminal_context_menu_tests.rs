//! Unit tests for `TerminalContextMenuState` grouping, selection movement, and viewport clamping.

use gpui::{point, px, size};
use uuid::Uuid;

use super::{
    MENU_MARGIN_PX, MenuEntry, TerminalContextMenuState, TerminalMenuAction, clamp_menu_origin,
};

fn base_state() -> TerminalContextMenuState {
    TerminalContextMenuState {
        session_id: Uuid::nil(),
        position: point(px(120.0), px(80.0)),
        link_url: None,
        has_selection: false,
        is_zoomed: false,
        is_popped_out: false,
        allow_splits: true,
        selected_index: 0,
    }
}

#[test]
fn entries_include_link_group_only_when_url_present() {
    let without_link = base_state();
    assert!(!without_link.entries().iter().any(|e| e.group == 0));

    let mut with_link = base_state();
    with_link.link_url = Some("https://example.com".to_owned());
    let entries = with_link.entries();
    let group0: Vec<_> = entries.iter().filter(|e| e.group == 0).collect();
    assert_eq!(group0.len(), 2);
    assert_eq!(
        group0[0].action,
        TerminalMenuAction::OpenLink("https://example.com".to_owned())
    );
    assert_eq!(group0[0].shortcut, Some("Ctrl+Click"));
    assert_eq!(
        group0[1].action,
        TerminalMenuAction::CopyLink("https://example.com".to_owned())
    );
}

#[test]
fn entries_gate_selection_zoom_and_split_actions() {
    let mut state = base_state();
    let entries = state.entries();

    let is_enabled = |entries: &[MenuEntry], action: TerminalMenuAction| -> Option<bool> {
        entries
            .iter()
            .find(|entry| entry.action == action)
            .map(|entry| entry.enabled)
    };

    assert_eq!(is_enabled(&entries, TerminalMenuAction::Copy), Some(false));
    assert_eq!(is_enabled(&entries, TerminalMenuAction::Paste), Some(true));
    assert_eq!(
        is_enabled(&entries, TerminalMenuAction::ResetZoom),
        Some(false)
    );
    assert_eq!(
        is_enabled(&entries, TerminalMenuAction::SplitRight),
        Some(true)
    );
    assert_eq!(
        is_enabled(&entries, TerminalMenuAction::ExplainWithAi),
        Some(false)
    );
    assert_eq!(
        is_enabled(&entries, TerminalMenuAction::SaveAsSnippet),
        Some(false)
    );
    assert_eq!(
        is_enabled(&entries, TerminalMenuAction::BroadcastToFleet),
        Some(false)
    );
    assert_eq!(
        entries
            .iter()
            .find(|entry| entry.action == TerminalMenuAction::TogglePopOut)
            .map(|entry| entry.label),
        Some("Pop Out Window")
    );

    state.has_selection = true;
    state.is_zoomed = true;
    state.is_popped_out = true;
    state.allow_splits = false;
    let updated = state.entries();

    assert_eq!(is_enabled(&updated, TerminalMenuAction::Copy), Some(true));
    assert_eq!(
        is_enabled(&updated, TerminalMenuAction::ResetZoom),
        Some(true)
    );
    assert_eq!(is_enabled(&updated, TerminalMenuAction::SplitRight), None);
    assert_eq!(is_enabled(&updated, TerminalMenuAction::SplitDown), None);
    assert_eq!(
        is_enabled(&updated, TerminalMenuAction::ExplainWithAi),
        Some(true)
    );
    assert_eq!(
        is_enabled(&updated, TerminalMenuAction::SaveAsSnippet),
        Some(true)
    );
    assert_eq!(
        is_enabled(&updated, TerminalMenuAction::BroadcastToFleet),
        Some(true)
    );
    assert_eq!(
        updated
            .iter()
            .find(|entry| entry.action == TerminalMenuAction::TogglePopOut)
            .map(|entry| entry.label),
        Some("Reattach Window")
    );
}

#[test]
fn move_selection_skips_disabled_entries_and_wraps() {
    let mut state = base_state();
    // Index 0 is Copy (disabled), index 1 is Paste (enabled).
    assert_eq!(state.selected_action(), None);

    state.move_selection(1);
    assert_eq!(state.selected_action(), Some(TerminalMenuAction::Paste));

    // Stepping backwards wraps past disabled Copy and selection-only group 4 items.
    state.move_selection(-1);
    assert_eq!(
        state.selected_action(),
        Some(TerminalMenuAction::TogglePopOut)
    );

    // Forward from TogglePopOut skips disabled Explain/Save/Broadcast and Copy, landing on Paste.
    state.move_selection(1);
    assert_eq!(state.selected_action(), Some(TerminalMenuAction::Paste));
}

#[test]
fn clamp_menu_origin_keeps_card_inside_viewport() {
    let viewport = size(px(800.0), px(600.0));
    let (x, y) = clamp_menu_origin(point(px(790.0), px(590.0)), 248.0, 320.0, viewport);
    assert_eq!(x, 800.0 - 248.0 - MENU_MARGIN_PX);
    assert_eq!(y, 600.0 - 320.0 - MENU_MARGIN_PX);

    let (min_x, min_y) = clamp_menu_origin(point(px(0.0), px(-5.0)), 248.0, 320.0, viewport);
    assert_eq!(min_x, MENU_MARGIN_PX);
    assert_eq!(min_y, MENU_MARGIN_PX);
}

//! Unified flat selectable item model and execution for Spotlight keyboard navigation.

use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use gpui::{Context, Window};
use uuid::Uuid;

use crate::app::BsshWorkspace;
use crate::theme_bridge::platform_shortcut;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpotlightAction {
    AddHost,
    NewLocalShell,
    OpenTunnels,
    OpenSnippets,
    OpenPairOps,
    ImportSshConfig,
    UnlockVault,
    RunSecurityAudit,
    KeyboardShortcuts,
    CustomizeWorkspace,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SpotlightEntry {
    Host { id: Uuid, name: String },
    Action(SpotlightAction),
    Workspace(WorkspaceMode),
}

pub(super) struct ActionSpec {
    pub(super) icon_name: &'static str,
    pub(super) label: &'static str,
    pub(super) hint: &'static str,
    pub(super) action: SpotlightAction,
    pub(super) enabled: bool,
}

pub(super) struct JumpSpec {
    pub(super) icon_name: &'static str,
    pub(super) label: &'static str,
    pub(super) mode: WorkspaceMode,
    pub(super) shortcut: &'static str,
}

pub(super) fn filtered_actions(ws: &BsshWorkspace, query_lc: &str) -> Vec<ActionSpec> {
    let modules = &ws.core.settings.modules;
    let new_shell_hint = platform_shortcut("⌘T", "^⇧T");
    let actions = [
        ActionSpec {
            icon_name: "plus",
            label: "Add New SSH Host",
            hint: "Modal",
            action: SpotlightAction::AddHost,
            enabled: true,
        },
        ActionSpec {
            icon_name: "terminal",
            label: "New Local Shell",
            hint: new_shell_hint,
            action: SpotlightAction::NewLocalShell,
            enabled: true,
        },
        ActionSpec {
            icon_name: "network",
            label: "Open Tunnels Drawer",
            hint: "Drawer",
            action: SpotlightAction::OpenTunnels,
            enabled: modules.tunnels,
        },
        ActionSpec {
            icon_name: "zap",
            label: "Open Snippets Drawer",
            hint: "Drawer",
            action: SpotlightAction::OpenSnippets,
            enabled: modules.snippets,
        },
        ActionSpec {
            icon_name: "users",
            label: "Open Pair Ops Live Room",
            hint: "E2E",
            action: SpotlightAction::OpenPairOps,
            enabled: modules.pair_ops,
        },
        ActionSpec {
            icon_name: "download",
            label: "Import ~/.ssh/config",
            hint: "Import",
            action: SpotlightAction::ImportSshConfig,
            enabled: true,
        },
        ActionSpec {
            icon_name: "lock",
            label: "Unlock Password Vault",
            hint: "Vault",
            action: SpotlightAction::UnlockVault,
            enabled: modules.credentials_vault,
        },
        ActionSpec {
            icon_name: "shield",
            label: "Run Security Audit",
            hint: "Audit",
            action: SpotlightAction::RunSecurityAudit,
            enabled: modules.trust,
        },
        ActionSpec {
            icon_name: "sliders",
            label: "Keyboard Shortcuts",
            hint: "Help",
            action: SpotlightAction::KeyboardShortcuts,
            enabled: true,
        },
        ActionSpec {
            icon_name: "settings",
            label: "Customize Workspace & Deck (Settings)",
            hint: "^,",
            action: SpotlightAction::CustomizeWorkspace,
            enabled: true,
        },
    ];

    actions
        .into_iter()
        .filter(|spec| {
            spec.enabled
                && (query_lc.is_empty()
                    || spec.label.to_ascii_lowercase().contains(query_lc)
                    || spec.hint.to_ascii_lowercase().contains(query_lc))
        })
        .collect()
}

pub(super) fn filtered_jumps(ws: &BsshWorkspace, query_lc: &str) -> Vec<JumpSpec> {
    let modules = &ws.core.settings.modules;
    let jumps = [
        JumpSpec {
            icon_name: "terminal",
            label: "Terminal Workspace",
            mode: WorkspaceMode::Focus,
            shortcut: "^1",
        },
        JumpSpec {
            icon_name: "network",
            label: "Topology Canvas",
            mode: WorkspaceMode::Canvas,
            shortcut: "^2",
        },
        JumpSpec {
            icon_name: "server",
            label: "Fleet Inventory",
            mode: WorkspaceMode::Fleet,
            shortcut: "^3",
        },
        JumpSpec {
            icon_name: "folder",
            label: "Local & SFTP Files",
            mode: WorkspaceMode::Files,
            shortcut: "^4",
        },
        JumpSpec {
            icon_name: "shield",
            label: "Trust & PQC Posture",
            mode: WorkspaceMode::Trust,
            shortcut: "^5",
        },
        JumpSpec {
            icon_name: "cpu",
            label: "AI Jail Gate",
            mode: WorkspaceMode::AiJail,
            shortcut: "^6",
        },
        JumpSpec {
            icon_name: "play",
            label: "Signed Session Replay",
            mode: WorkspaceMode::Replay,
            shortcut: "^7",
        },
        JumpSpec {
            icon_name: "clock",
            label: "Job Scheduler",
            mode: WorkspaceMode::Scheduler,
            shortcut: "^8",
        },
        JumpSpec {
            icon_name: "settings",
            label: "Preferences & Themes",
            mode: WorkspaceMode::Settings,
            shortcut: "^,",
        },
    ];

    jumps
        .into_iter()
        .filter(|spec| {
            modules.is_mode_enabled(spec.mode)
                && (query_lc.is_empty() || spec.label.to_ascii_lowercase().contains(query_lc))
        })
        .collect()
}

/// Builds the exact flat ordered list of selectable Spotlight items (`Host`, `Action`, `Workspace`).
pub(crate) fn collect_spotlight_entries(ws: &BsshWorkspace) -> Vec<SpotlightEntry> {
    let raw_query = &ws.spotlight_field.value;
    let query_lc = raw_query.trim().to_ascii_lowercase();
    let hosts = ws.core.spotlight_filter(raw_query, ws.spotlight_pq_only);
    let actions = filtered_actions(ws, &query_lc);
    let jumps = filtered_jumps(ws, &query_lc);

    let mut entries = Vec::with_capacity(hosts.len() + actions.len() + jumps.len());
    for host in hosts {
        entries.push(SpotlightEntry::Host {
            id: host.id,
            name: host.name.clone(),
        });
    }
    for act in actions {
        entries.push(SpotlightEntry::Action(act.action));
    }
    for jump in jumps {
        entries.push(SpotlightEntry::Workspace(jump.mode));
    }
    entries
}

pub(crate) fn dispatch_spotlight_action(ws: &mut BsshWorkspace, action: SpotlightAction) {
    match action {
        SpotlightAction::AddHost => {
            ws.core.set_overlay(OverlayKind::None);
            ws.open_add_host_modal();
        }
        SpotlightAction::NewLocalShell => {
            ws.core.set_overlay(OverlayKind::None);
            if let Err(err) = ws.core.spawn_local_shell("shell") {
                ws.push_toast(format!("Failed to open local shell: {err}"));
            }
        }
        SpotlightAction::OpenTunnels => ws.toggle_overlay(OverlayKind::Tunnels),
        SpotlightAction::OpenSnippets => ws.toggle_overlay(OverlayKind::Snippets),
        SpotlightAction::OpenPairOps => ws.toggle_overlay(OverlayKind::PairOps),
        SpotlightAction::ImportSshConfig => {
            ws.core.set_overlay(OverlayKind::None);
            match ws.core.import_ssh_config() {
                Ok(count) => ws.push_toast(format!("Imported {count} host(s) from ~/.ssh/config")),
                Err(err) => ws.push_toast(format!("SSH config import failed: {err}")),
            }
        }
        SpotlightAction::UnlockVault => {
            ws.core.set_overlay(OverlayKind::None);
            ws.settings_tab = 3;
            ws.core.set_mode(WorkspaceMode::Settings);
        }
        SpotlightAction::RunSecurityAudit => {
            ws.core.set_overlay(OverlayKind::None);
            ws.trust_tab = 2;
            ws.core.set_mode(WorkspaceMode::Trust);
            ws.core.run_security_audit();
            ws.push_toast("Started security posture audit");
        }
        SpotlightAction::KeyboardShortcuts => ws.toggle_overlay(OverlayKind::Shortcuts),
        SpotlightAction::CustomizeWorkspace => {
            ws.core.set_overlay(OverlayKind::None);
            ws.settings_tab = 0;
            ws.core.set_mode(WorkspaceMode::Settings);
        }
    }
}

/// Executes a selected Spotlight entry (Host, Action, or Workspace) and cleans up palette state.
pub(crate) fn execute_spotlight_entry(
    ws: &mut BsshWorkspace,
    entry: SpotlightEntry,
    window: &mut Window,
    cx: &mut Context<BsshWorkspace>,
) {
    ws.spotlight_selected_index = 0;
    match entry {
        SpotlightEntry::Host { id, name } => {
            ws.core.set_overlay(OverlayKind::None);
            ws.spotlight_field.clear();
            match ws.core.connect_fleet_item(id) {
                Ok(_) => {
                    window.focus(&ws.focus_handle, cx);
                    ws.push_toast(format!("Connected to {name}"));
                }
                Err(err) => {
                    ws.push_toast(format!("Connect failed ({name}): {err}"));
                }
            }
        }
        SpotlightEntry::Action(action) => {
            ws.spotlight_field.clear();
            dispatch_spotlight_action(ws, action);
            window.focus(&ws.focus_handle, cx);
        }
        SpotlightEntry::Workspace(mode) => {
            if matches!(mode, WorkspaceMode::Scheduler) {
                ws.core.refresh_scheduler();
            }
            ws.spotlight_field.clear();
            ws.core.set_mode(mode);
            ws.core.set_overlay(OverlayKind::None);
            window.focus(&ws.focus_handle, cx);
        }
    }
}

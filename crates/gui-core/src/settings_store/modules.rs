//! Modular workspace presets, dock destinations, enabled module flags, and
//! terminal behavior configuration persisted inside [`super::PersistedGuiSettings`].

use serde::{Deserialize, Serialize};

use crate::events::WorkspaceMode;

/// Pinnable destination items in the v3 workspace navigation dock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DockItemId {
    Canvas,
    Focus,
    Fleet,
    Files,
    Tunnels,
    Snippets,
    PairOps,
    AiJail,
    Trust,
    Replay,
    Settings,
}

impl DockItemId {
    pub const ALL: [DockItemId; 11] = [
        Self::Canvas,
        Self::Focus,
        Self::Fleet,
        Self::Files,
        Self::Tunnels,
        Self::Snippets,
        Self::PairOps,
        Self::AiJail,
        Self::Trust,
        Self::Replay,
        Self::Settings,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Canvas => "Canvas",
            Self::Focus => "Focus",
            Self::Fleet => "Fleet",
            Self::Files => "Files",
            Self::Tunnels => "Tunnels",
            Self::Snippets => "Snippets",
            Self::PairOps => "Pair Ops",
            Self::AiJail => "AI Jail",
            Self::Trust => "Trust",
            Self::Replay => "Replay",
            Self::Settings => "Settings",
        }
    }

    pub fn icon_name(self) -> &'static str {
        match self {
            Self::Canvas => "terminal",
            Self::Focus => "columns",
            Self::Fleet => "globe",
            Self::Files => "folder",
            Self::Tunnels => "network",
            Self::Snippets => "zap",
            Self::PairOps => "users",
            Self::AiJail => "sparkles",
            Self::Trust => "shield",
            Self::Replay => "play",
            Self::Settings => "settings",
        }
    }

    pub fn is_overlay(self) -> bool {
        matches!(self, Self::Tunnels | Self::Snippets | Self::PairOps)
    }
}

/// Curated workspace presets controlling enabled modules and pinned dock items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkspacePreset {
    MinimalSsh,
    Operator,
    FullEnterprise,
}

impl WorkspacePreset {
    pub const ALL: [WorkspacePreset; 3] = [Self::MinimalSsh, Self::Operator, Self::FullEnterprise];

    pub fn label(self) -> &'static str {
        match self {
            Self::MinimalSsh => "Minimal SSH",
            Self::Operator => "Operator",
            Self::FullEnterprise => "Full Enterprise",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::MinimalSsh => {
                "Focused SSH workspace with Canvas, Fleet, Files, Tunnels, Snippets, and Credentials Vault."
            }
            Self::Operator => {
                "Balanced daily-driver deck with AI Jail, Trust, and Session Replay enabled."
            }
            Self::FullEnterprise => {
                "Full enterprise deck with Focus mode, Pair Ops, AI Jail, Trust, and Replay pinned."
            }
        }
    }
}

/// Feature module enablement flags for the modular workspace deck.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnabledModules {
    pub files: bool,
    pub tunnels: bool,
    pub snippets: bool,
    pub pair_ops: bool,
    pub ai_jail: bool,
    pub trust: bool,
    pub teams: bool,
    pub replay: bool,
    pub credentials_vault: bool,
    pub kerberos: bool,
    pub cloud_sources: bool,
}

impl Default for EnabledModules {
    fn default() -> Self {
        Self {
            files: true,
            tunnels: true,
            snippets: true,
            pair_ops: true,
            ai_jail: true,
            trust: true,
            teams: true,
            replay: true,
            credentials_vault: true,
            kerberos: true,
            cloud_sources: true,
        }
    }
}

impl EnabledModules {
    pub fn is_dock_item_enabled(&self, item: DockItemId) -> bool {
        match item {
            DockItemId::Canvas | DockItemId::Focus | DockItemId::Fleet | DockItemId::Settings => {
                true
            }
            DockItemId::Files => self.files,
            DockItemId::Tunnels => self.tunnels,
            DockItemId::Snippets => self.snippets,
            DockItemId::PairOps => self.pair_ops,
            DockItemId::AiJail => self.ai_jail,
            DockItemId::Trust => self.trust,
            DockItemId::Replay => self.replay,
        }
    }

    pub fn is_mode_enabled(&self, mode: WorkspaceMode) -> bool {
        match mode {
            WorkspaceMode::Canvas
            | WorkspaceMode::Focus
            | WorkspaceMode::Fleet
            | WorkspaceMode::Settings => true,
            WorkspaceMode::Files => self.files,
            WorkspaceMode::AiJail => self.ai_jail,
            WorkspaceMode::Trust => self.trust,
            WorkspaceMode::Replay => self.replay,
        }
    }
}

/// Persisted terminal interaction and safety preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminalBehaviorConfig {
    pub scrollback_lines: u32,
    pub copy_on_select: bool,
    pub confirm_multiline_paste: bool,
    pub auto_record_sessions: bool,
    pub confirm_destructive_actions: bool,
}

impl Default for TerminalBehaviorConfig {
    fn default() -> Self {
        Self {
            scrollback_lines: 5000,
            copy_on_select: false,
            confirm_multiline_paste: true,
            auto_record_sessions: false,
            confirm_destructive_actions: true,
        }
    }
}

pub(super) fn default_operator_dock_items() -> Vec<DockItemId> {
    vec![
        DockItemId::Canvas,
        DockItemId::Fleet,
        DockItemId::Files,
        DockItemId::Tunnels,
        DockItemId::Snippets,
        DockItemId::AiJail,
        DockItemId::Trust,
        DockItemId::Replay,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_item_metadata_and_overlay_flags() {
        assert_eq!(DockItemId::ALL.len(), 11);
        assert_eq!(DockItemId::PairOps.label(), "Pair Ops");
        assert_eq!(DockItemId::AiJail.label(), "AI Jail");
        assert_eq!(DockItemId::Canvas.icon_name(), "terminal");
        assert_eq!(DockItemId::Settings.icon_name(), "settings");

        for item in DockItemId::ALL {
            assert!(!item.label().is_empty());
            assert!(!item.icon_name().is_empty());
        }

        assert!(DockItemId::Tunnels.is_overlay());
        assert!(DockItemId::Snippets.is_overlay());
        assert!(DockItemId::PairOps.is_overlay());
        assert!(!DockItemId::Canvas.is_overlay());
        assert!(!DockItemId::Files.is_overlay());
        assert!(!DockItemId::Settings.is_overlay());
    }

    #[test]
    fn enabled_modules_always_allow_core_destinations() {
        let mut modules = EnabledModules {
            files: false,
            tunnels: false,
            snippets: false,
            pair_ops: false,
            ai_jail: false,
            trust: false,
            teams: false,
            replay: false,
            credentials_vault: false,
            kerberos: false,
            cloud_sources: false,
        };

        assert!(modules.is_dock_item_enabled(DockItemId::Canvas));
        assert!(modules.is_dock_item_enabled(DockItemId::Focus));
        assert!(modules.is_dock_item_enabled(DockItemId::Fleet));
        assert!(modules.is_dock_item_enabled(DockItemId::Settings));
        assert!(!modules.is_dock_item_enabled(DockItemId::Files));
        assert!(!modules.is_dock_item_enabled(DockItemId::AiJail));
        assert!(!modules.is_dock_item_enabled(DockItemId::Replay));

        assert!(modules.is_mode_enabled(WorkspaceMode::Canvas));
        assert!(modules.is_mode_enabled(WorkspaceMode::Focus));
        assert!(modules.is_mode_enabled(WorkspaceMode::Fleet));
        assert!(modules.is_mode_enabled(WorkspaceMode::Settings));
        assert!(!modules.is_mode_enabled(WorkspaceMode::Files));
        assert!(!modules.is_mode_enabled(WorkspaceMode::Trust));

        modules.trust = true;
        assert!(modules.is_mode_enabled(WorkspaceMode::Trust));
        assert!(modules.is_dock_item_enabled(DockItemId::Trust));
    }

    #[test]
    fn terminal_behavior_defaults_and_presets_metadata() {
        let term = TerminalBehaviorConfig::default();
        assert_eq!(term.scrollback_lines, 5000);
        assert!(!term.copy_on_select);
        assert!(term.confirm_multiline_paste);
        assert!(!term.auto_record_sessions);
        assert!(term.confirm_destructive_actions);

        assert_eq!(WorkspacePreset::ALL.len(), 3);
        for preset in WorkspacePreset::ALL {
            assert!(!preset.label().is_empty());
            assert!(!preset.description().is_empty());
        }
    }
}

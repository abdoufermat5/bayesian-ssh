//! Modular workspace presets, dock destinations, enabled module flags, and
//! terminal behavior configuration persisted inside [`super::PersistedGuiSettings`].

use serde::{Deserialize, Serialize};

use super::default_true;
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
    Scheduler,
    Settings,
}

impl DockItemId {
    pub const ALL: [DockItemId; 12] = [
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
        Self::Scheduler,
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
            Self::Scheduler => "Scheduler",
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
            Self::AiJail => "cpu",
            Self::Trust => "shield",
            Self::Replay => "play",
            Self::Scheduler => "clock",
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
    #[serde(default = "default_true")]
    pub scheduler: bool,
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
            scheduler: true,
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
            DockItemId::Scheduler => self.scheduler,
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
            WorkspaceMode::Scheduler => self.scheduler,
        }
    }
}

/// Action performed when right-clicking inside a terminal pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RightClickAction {
    #[default]
    ContextMenu,
    Paste,
    SmartCopyOrPaste,
}

impl RightClickAction {
    /// All selectable right-click actions in display order.
    pub const ALL: [Self; 3] = [Self::ContextMenu, Self::Paste, Self::SmartCopyOrPaste];

    /// Short display label for settings controls.
    pub fn label(self) -> &'static str {
        match self {
            Self::ContextMenu => "Context Menu",
            Self::Paste => "Paste",
            Self::SmartCopyOrPaste => "Smart Copy / Paste",
        }
    }

    /// Brief explanatory summary describing this right-click behavior.
    pub fn summary(self) -> &'static str {
        match self {
            Self::ContextMenu => "Open the terminal context menu on right-click.",
            Self::Paste => "Paste clipboard contents directly on right-click.",
            Self::SmartCopyOrPaste => {
                "Copy active selection on right-click, or paste when nothing is selected."
            }
        }
    }
}

/// Security policy governing OSC 52 clipboard escape sequences from terminal sessions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Osc52Policy {
    Off,
    #[default]
    CopyOnly,
    Prompt,
}

impl Osc52Policy {
    /// All selectable OSC 52 clipboard policies in display order.
    pub const ALL: [Self; 3] = [Self::Off, Self::CopyOnly, Self::Prompt];

    /// Short display label for settings controls.
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::CopyOnly => "Copy Only",
            Self::Prompt => "Prompt",
        }
    }

    /// Brief explanatory summary describing this OSC 52 policy.
    pub fn summary(self) -> &'static str {
        match self {
            Self::Off => "Ignore all OSC 52 clipboard write and read requests.",
            Self::CopyOnly => {
                "Allow remote programs to write to the clipboard; block clipboard reads."
            }
            Self::Prompt => {
                "Allow clipboard writes and prompt before granting clipboard read requests."
            }
        }
    }
}

/// Visual cursor shape rendered inside terminal panes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CursorStyleSetting {
    #[default]
    Block,
    Beam,
    Underline,
}

impl CursorStyleSetting {
    /// All selectable terminal cursor shapes in display order.
    pub const ALL: [Self; 3] = [Self::Block, Self::Beam, Self::Underline];

    /// Short display label for settings controls.
    pub fn label(self) -> &'static str {
        match self {
            Self::Block => "Block",
            Self::Beam => "Beam",
            Self::Underline => "Underline",
        }
    }
}

/// Persisted terminal interaction, appearance, and safety preferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminalBehaviorConfig {
    pub scrollback_lines: u32,
    pub copy_on_select: bool,
    pub confirm_multiline_paste: bool,
    pub auto_record_sessions: bool,
    pub confirm_destructive_actions: bool,
    pub right_click_action: RightClickAction,
    pub middle_click_paste: bool,
    pub smart_ctrl_c_v: bool,
    pub clear_selection_on_copy: bool,
    pub trim_trailing_newline_on_paste: bool,
    pub osc52_policy: Osc52Policy,
    pub scroll_to_bottom_on_input: bool,
    pub visual_bell: bool,
    pub font_family: String,
    pub cursor_style: CursorStyleSetting,
    pub cursor_blink: bool,
}

impl Default for TerminalBehaviorConfig {
    fn default() -> Self {
        Self {
            scrollback_lines: 5000,
            copy_on_select: false,
            confirm_multiline_paste: true,
            auto_record_sessions: false,
            confirm_destructive_actions: true,
            right_click_action: RightClickAction::ContextMenu,
            middle_click_paste: true,
            smart_ctrl_c_v: false,
            clear_selection_on_copy: false,
            trim_trailing_newline_on_paste: false,
            osc52_policy: Osc52Policy::CopyOnly,
            scroll_to_bottom_on_input: true,
            visual_bell: true,
            font_family: "JetBrains Mono".to_string(),
            cursor_style: CursorStyleSetting::Block,
            cursor_blink: true,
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
        DockItemId::Scheduler,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_item_metadata_and_overlay_flags() {
        assert_eq!(DockItemId::ALL.len(), 12);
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
            scheduler: false,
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
        assert!(!modules.is_dock_item_enabled(DockItemId::Scheduler));

        assert!(modules.is_mode_enabled(WorkspaceMode::Canvas));
        assert!(modules.is_mode_enabled(WorkspaceMode::Focus));
        assert!(modules.is_mode_enabled(WorkspaceMode::Fleet));
        assert!(modules.is_mode_enabled(WorkspaceMode::Settings));
        assert!(!modules.is_mode_enabled(WorkspaceMode::Files));
        assert!(!modules.is_mode_enabled(WorkspaceMode::Trust));
        assert!(!modules.is_mode_enabled(WorkspaceMode::Scheduler));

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
        assert_eq!(term.right_click_action, RightClickAction::ContextMenu);
        assert!(term.middle_click_paste);
        assert!(!term.smart_ctrl_c_v);
        assert!(!term.clear_selection_on_copy);
        assert!(!term.trim_trailing_newline_on_paste);
        assert_eq!(term.osc52_policy, Osc52Policy::CopyOnly);
        assert!(term.scroll_to_bottom_on_input);
        assert!(term.visual_bell);
        assert_eq!(term.font_family, "JetBrains Mono");
        assert_eq!(term.cursor_style, CursorStyleSetting::Block);
        assert!(term.cursor_blink);

        assert_eq!(WorkspacePreset::ALL.len(), 3);
        for preset in WorkspacePreset::ALL {
            assert!(!preset.label().is_empty());
            assert!(!preset.description().is_empty());
        }
    }

    #[test]
    fn terminal_behavior_enum_metadata_and_defaults() {
        assert_eq!(RightClickAction::default(), RightClickAction::ContextMenu);
        assert_eq!(
            RightClickAction::ALL,
            [
                RightClickAction::ContextMenu,
                RightClickAction::Paste,
                RightClickAction::SmartCopyOrPaste,
            ]
        );
        for action in RightClickAction::ALL {
            assert!(!action.label().is_empty());
            assert!(!action.summary().is_empty());
        }

        assert_eq!(Osc52Policy::default(), Osc52Policy::CopyOnly);
        assert_eq!(
            Osc52Policy::ALL,
            [Osc52Policy::Off, Osc52Policy::CopyOnly, Osc52Policy::Prompt]
        );
        for policy in Osc52Policy::ALL {
            assert!(!policy.label().is_empty());
            assert!(!policy.summary().is_empty());
        }

        assert_eq!(CursorStyleSetting::default(), CursorStyleSetting::Block);
        assert_eq!(
            CursorStyleSetting::ALL,
            [
                CursorStyleSetting::Block,
                CursorStyleSetting::Beam,
                CursorStyleSetting::Underline,
            ]
        );
        for style in CursorStyleSetting::ALL {
            assert!(!style.label().is_empty());
        }
    }

    #[test]
    fn legacy_terminal_behavior_json_deserializes_with_new_defaults() {
        let legacy_json = r#"{
            "scrollback_lines": 12000,
            "copy_on_select": true,
            "confirm_multiline_paste": false,
            "auto_record_sessions": true,
            "confirm_destructive_actions": false
        }"#;
        let parsed: TerminalBehaviorConfig =
            serde_json::from_str(legacy_json).expect("legacy TerminalBehaviorConfig JSON");

        assert_eq!(parsed.scrollback_lines, 12_000);
        assert!(parsed.copy_on_select);
        assert!(!parsed.confirm_multiline_paste);
        assert!(parsed.auto_record_sessions);
        assert!(!parsed.confirm_destructive_actions);

        assert_eq!(parsed.right_click_action, RightClickAction::ContextMenu);
        assert!(parsed.middle_click_paste);
        assert!(!parsed.smart_ctrl_c_v);
        assert!(!parsed.clear_selection_on_copy);
        assert!(!parsed.trim_trailing_newline_on_paste);
        assert_eq!(parsed.osc52_policy, Osc52Policy::CopyOnly);
        assert!(parsed.scroll_to_bottom_on_input);
        assert!(parsed.visual_bell);
        assert_eq!(parsed.font_family, "JetBrains Mono");
        assert_eq!(parsed.cursor_style, CursorStyleSetting::Block);
        assert!(parsed.cursor_blink);
    }
}

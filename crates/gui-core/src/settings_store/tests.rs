use super::*;

#[test]
fn roundtrip_and_unix_0600_permissions() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("nested").join("gui-settings.json");

    let mut custom = PersistedGuiSettings {
        theme: ThemeId::NordicBrass,
        effects: GpuEffectsConfig {
            window_blur: true,
            aurora_opacity: 0.08,
            reduced_motion: true,
            font_size_px: 15.0,
            line_height: 1.5,
        },
        pqc_policy: PqcPolicySetting::Require,
        sidebar_open: false,
        mux_mode: DefaultMuxMode::BsshMux,
        dock_always_expanded: true,
        terminal: TerminalBehaviorConfig {
            scrollback_lines: 10_000,
            copy_on_select: true,
            confirm_multiline_paste: false,
            auto_record_sessions: true,
            confirm_destructive_actions: true,
            right_click_action: RightClickAction::SmartCopyOrPaste,
            middle_click_paste: false,
            smart_ctrl_c_v: true,
            clear_selection_on_copy: true,
            trim_trailing_newline_on_paste: true,
            osc52_policy: Osc52Policy::Prompt,
            scroll_to_bottom_on_input: false,
            visual_bell: false,
            font_family: "Fira Code".to_string(),
            cursor_style: CursorStyleSetting::Beam,
            cursor_blink: false,
        },
        auto_check_updates: false,
        update_channel: UpdateChannelSetting::Prerelease,
        dismissed_update_version: Some("3.1.0-rc.1".into()),
        ..PersistedGuiSettings::default()
    };
    custom.apply_preset(WorkspacePreset::MinimalSsh);

    save_to(&path, &custom).expect("save ok");
    let loaded = load_from(&path).expect("load ok");
    assert_eq!(loaded, custom);

    #[cfg(unix)]
    {
        let mode = fs::metadata(&path).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "expected 0600 permissions, got {mode:o}");
    }
}

#[test]
fn missing_and_corrupt_files_fall_back_to_defaults() {
    let dir = tempfile::tempdir().expect("tempdir");
    let missing = dir.path().join("does-not-exist.json");
    assert!(load_from(&missing).is_err());
    let fallback_missing = load_or_default(&missing);
    assert_eq!(fallback_missing, PersistedGuiSettings::default());
    assert!(fallback_missing.sidebar_open);
    assert!(!fallback_missing.dock_always_expanded);

    let corrupt = dir.path().join("corrupt.json");
    fs::write(&corrupt, "{ not valid json").expect("write corrupt");
    assert!(load_from(&corrupt).is_err());
    let fallback_corrupt = load_or_default(&corrupt);
    assert_eq!(fallback_corrupt, PersistedGuiSettings::default());
}

#[test]
fn legacy_json_deserializes_with_new_defaults() {
    let legacy = r#"{
        "theme": "NordicBrass",
        "pqc_policy": "Require",
        "sidebar_open": false,
        "mux_mode": "Tmux"
    }"#;
    let parsed: PersistedGuiSettings =
        serde_json::from_str(legacy).expect("legacy JSON should deserialize");
    assert_eq!(parsed.theme, ThemeId::NordicBrass);
    assert_eq!(parsed.pqc_policy, PqcPolicySetting::Require);
    assert!(!parsed.sidebar_open);
    assert_eq!(parsed.mux_mode, DefaultMuxMode::Tmux);
    assert_eq!(parsed.modules, EnabledModules::default());
    assert_eq!(parsed.dock_items, modules::default_operator_dock_items());
    assert!(!parsed.dock_always_expanded);
    assert_eq!(parsed.terminal, TerminalBehaviorConfig::default());
    assert!(parsed.auto_check_updates);
    assert_eq!(parsed.update_channel, UpdateChannelSetting::Stable);
    assert_eq!(parsed.dismissed_update_version, None);
}

#[test]
fn update_channel_setting_metadata() {
    use bayesian_ssh::services::update::UpdateChannel;
    assert_eq!(
        UpdateChannelSetting::ALL,
        [
            UpdateChannelSetting::Stable,
            UpdateChannelSetting::Prerelease
        ]
    );
    assert_eq!(UpdateChannelSetting::Stable.label(), "Stable");
    assert_eq!(UpdateChannelSetting::Prerelease.label(), "Pre-release");
    assert_eq!(
        UpdateChannelSetting::Stable.to_update_channel(),
        UpdateChannel::Stable
    );
    assert_eq!(
        UpdateChannelSetting::Prerelease.to_update_channel(),
        UpdateChannel::Prerelease
    );
}

#[test]
fn presets_configure_modules_and_dock_items() {
    let mut settings = PersistedGuiSettings::default();

    settings.apply_preset(WorkspacePreset::MinimalSsh);
    assert!(settings.modules.files);
    assert!(settings.modules.tunnels);
    assert!(settings.modules.snippets);
    assert!(settings.modules.credentials_vault);
    assert!(!settings.modules.pair_ops);
    assert!(!settings.modules.ai_jail);
    assert!(!settings.modules.trust);
    assert!(!settings.modules.teams);
    assert!(!settings.modules.replay);
    assert!(!settings.modules.scheduler);
    assert!(!settings.modules.kerberos);
    assert!(!settings.modules.cloud_sources);
    assert_eq!(
        settings.dock_items,
        vec![
            DockItemId::Canvas,
            DockItemId::Fleet,
            DockItemId::Files,
            DockItemId::Tunnels,
            DockItemId::Snippets,
        ]
    );

    settings.apply_preset(WorkspacePreset::Operator);
    assert_eq!(settings.modules, EnabledModules::default());
    assert_eq!(settings.dock_items.len(), 9);

    settings.apply_preset(WorkspacePreset::FullEnterprise);
    assert_eq!(settings.modules, EnabledModules::default());
    assert_eq!(settings.dock_items.len(), 11);
    assert!(settings.is_pinned_in_dock(DockItemId::Focus));
    assert!(settings.is_pinned_in_dock(DockItemId::PairOps));
    assert!(settings.is_pinned_in_dock(DockItemId::Scheduler));
}

#[test]
fn dock_filtering_deduplication_toggling_and_reordering() {
    let mut settings = PersistedGuiSettings::default();
    settings.modules.ai_jail = false;
    settings.dock_items = vec![
        DockItemId::Canvas,
        DockItemId::AiJail,
        DockItemId::Canvas,
        DockItemId::Files,
    ];
    assert_eq!(
        settings.effective_dock_items(),
        vec![DockItemId::Canvas, DockItemId::Files]
    );

    // Fallback when all pinned items are disabled.
    settings.modules.files = false;
    settings.dock_items = vec![DockItemId::Files, DockItemId::AiJail];
    assert_eq!(
        settings.effective_dock_items(),
        vec![DockItemId::Canvas, DockItemId::Fleet]
    );

    // Reordering and boundary clamping.
    settings.dock_items = vec![DockItemId::Canvas, DockItemId::Fleet, DockItemId::Settings];
    settings.move_dock_item(DockItemId::Fleet, -1);
    assert_eq!(
        settings.dock_items,
        vec![DockItemId::Fleet, DockItemId::Canvas, DockItemId::Settings]
    );
    settings.move_dock_item(DockItemId::Fleet, -1);
    assert_eq!(settings.dock_items[0], DockItemId::Fleet);
    settings.move_dock_item(DockItemId::Canvas, 1);
    assert_eq!(
        settings.dock_items,
        vec![DockItemId::Fleet, DockItemId::Settings, DockItemId::Canvas]
    );

    // Toggling preserves the last remaining item.
    settings.dock_items = vec![DockItemId::Canvas, DockItemId::Fleet];
    settings.toggle_dock_item(DockItemId::Fleet);
    assert_eq!(settings.dock_items, vec![DockItemId::Canvas]);
    settings.toggle_dock_item(DockItemId::Canvas);
    assert_eq!(settings.dock_items, vec![DockItemId::Canvas]);
    settings.toggle_dock_item(DockItemId::Trust);
    assert_eq!(
        settings.dock_items,
        vec![DockItemId::Canvas, DockItemId::Trust]
    );
}

#[test]
fn mux_mode_metadata() {
    assert_eq!(DefaultMuxMode::ALL.len(), 3);
    assert_eq!(DefaultMuxMode::None.as_str(), "none");
    assert_eq!(DefaultMuxMode::Tmux.label(), "tmux");
    assert_eq!(DefaultMuxMode::BsshMux.as_str(), "bssh-mux");
}

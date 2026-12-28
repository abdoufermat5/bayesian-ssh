//! Cached provider specs, form state helpers, visibility predicates, and source kind formatting.

use std::collections::HashMap;
use std::sync::OnceLock;

use bayesian_ssh::models::{Source, SourceKind};
use bayesian_ssh::services::inventory::discover::{
    DetectedSource, ProviderFieldKind, ProviderFieldSpec, ProviderFormSpec,
    all_provider_form_specs, which_in_path,
};
use gpui::Rgba;

use super::EDIT_SECRET_PLACEHOLDER;
use crate::app::BsshWorkspace;
use crate::components::text_input::TextFieldState;
use crate::theme_bridge::PaletteTokens;

pub(super) fn cached_provider_form_specs() -> &'static [ProviderFormSpec] {
    static SPECS: OnceLock<Vec<ProviderFormSpec>> = OnceLock::new();
    SPECS.get_or_init(all_provider_form_specs)
}

pub(super) fn cached_spec_for_kind(kind: SourceKind) -> Option<&'static ProviderFormSpec> {
    cached_provider_form_specs().iter().find(|s| s.kind == kind)
}

/// Memoized `$PATH` availability check for render hot paths so painting never stats `$PATH`.
pub(super) fn cached_which_in_path(bin: &str) -> bool {
    static CLI_CACHE: OnceLock<HashMap<String, bool>> = OnceLock::new();
    let map = CLI_CACHE.get_or_init(|| {
        let mut cache = HashMap::new();
        for spec in cached_provider_form_specs() {
            if let Some(cli) = &spec.requires_cli {
                cache
                    .entry(cli.clone())
                    .or_insert_with(|| which_in_path(cli));
            }
        }
        cache
    });
    map.get(bin).copied().unwrap_or(false)
}

pub(super) fn current_spec(ws: &BsshWorkspace) -> &'static ProviderFormSpec {
    let specs = cached_provider_form_specs();
    let idx = ws.source_kind_index.min(specs.len().saturating_sub(1));
    &specs[idx]
}

pub(super) fn seed_form_defaults(ws: &mut BsshWorkspace, spec: &ProviderFormSpec) {
    ws.source_form_fields.clear();
    ws.source_form_bools.clear();
    ws.source_form_selects.clear();
    ws.source_show_advanced = false;
    for field in &spec.fields {
        match &field.kind {
            ProviderFieldKind::Bool => {
                ws.source_form_bools
                    .insert(field.key.clone(), parse_bool_str(&field.default_value));
            }
            ProviderFieldKind::Select(_) => {
                if !field.default_value.is_empty() {
                    ws.source_form_selects
                        .insert(field.key.clone(), field.default_value.clone());
                }
            }
            ProviderFieldKind::Secret => {
                ws.source_form_fields
                    .insert(field.key.clone(), TextFieldState::new(&field.placeholder));
            }
            ProviderFieldKind::Text | ProviderFieldKind::Path | ProviderFieldKind::Number => {
                let state = if field.default_value.is_empty() {
                    TextFieldState::new(&field.placeholder)
                } else {
                    TextFieldState::with_value(&field.placeholder, &field.default_value)
                };
                ws.source_form_fields.insert(field.key.clone(), state);
            }
        }
    }
}

pub(super) fn reset_source_form(ws: &mut BsshWorkspace) {
    let spec = current_spec(ws);
    ws.source_editing_id = None;
    ws.source_name_field.clear();
    ws.source_active_key = None;
    ws.source_testing = false;
    ws.core.last_source_test = None;
    seed_form_defaults(ws, spec);
}

pub(super) fn populate_form_from_source(ws: &mut BsshWorkspace, source: &Source) {
    let specs = cached_provider_form_specs();
    if let Some((idx, spec)) = specs
        .iter()
        .enumerate()
        .find(|(_, s)| s.kind == source.kind)
    {
        ws.source_kind_index = idx;
        ws.source_editing_id = Some(source.id);
        ws.source_name_field.set_value(&source.name);
        populate_fields_from_json(ws, spec, &source.config, true);
    }
}

pub(super) fn populate_form_from_detected(ws: &mut BsshWorkspace, detected: &DetectedSource) {
    let specs = cached_provider_form_specs();
    if let Some((idx, spec)) = specs
        .iter()
        .enumerate()
        .find(|(_, s)| s.kind == detected.kind)
    {
        ws.source_kind_index = idx;
        ws.source_editing_id = None;
        ws.source_name_field.set_value(&detected.suggested_name);
        populate_fields_from_json(ws, spec, &detected.config, false);
    }
}

fn populate_fields_from_json(
    ws: &mut BsshWorkspace,
    spec: &ProviderFormSpec,
    config: &serde_json::Value,
    blank_secrets: bool,
) {
    ws.source_form_fields.clear();
    ws.source_form_bools.clear();
    ws.source_form_selects.clear();
    ws.source_active_key = None;
    ws.source_pending_remove = None;
    ws.source_testing = false;
    ws.core.last_source_test = None;

    let mut has_nondefault_advanced = false;
    for field in &spec.fields {
        let raw_val = config.get(&field.key);
        match &field.kind {
            ProviderFieldKind::Secret => {
                let ph = if blank_secrets {
                    EDIT_SECRET_PLACEHOLDER
                } else {
                    &field.placeholder
                };
                ws.source_form_fields
                    .insert(field.key.clone(), TextFieldState::new(ph));
            }
            ProviderFieldKind::Bool => {
                let parsed = raw_val
                    .and_then(|v| v.as_bool().or_else(|| v.as_str().map(parse_bool_str)))
                    .unwrap_or_else(|| parse_bool_str(&field.default_value));
                if field.advanced && parsed != parse_bool_str(&field.default_value) {
                    has_nondefault_advanced = true;
                }
                ws.source_form_bools.insert(field.key.clone(), parsed);
            }
            ProviderFieldKind::Select(_) => {
                let val = raw_val
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| field.default_value.clone());
                if !val.is_empty() {
                    ws.source_form_selects.insert(field.key.clone(), val);
                }
            }
            ProviderFieldKind::Number => {
                let val = raw_val
                    .and_then(|v| {
                        v.as_u64()
                            .map(|n| n.to_string())
                            .or_else(|| v.as_i64().map(|n| n.to_string()))
                            .or_else(|| v.as_str().map(str::to_string))
                    })
                    .unwrap_or_else(|| field.default_value.clone());
                if field.advanced && !val.is_empty() && val != field.default_value {
                    has_nondefault_advanced = true;
                }
                let state = if val.is_empty() {
                    TextFieldState::new(&field.placeholder)
                } else {
                    TextFieldState::with_value(&field.placeholder, val)
                };
                ws.source_form_fields.insert(field.key.clone(), state);
            }
            ProviderFieldKind::Text | ProviderFieldKind::Path => {
                let val = raw_val
                    .map(|v| match v {
                        serde_json::Value::String(s) => s.clone(),
                        serde_json::Value::Array(arr) => arr
                            .iter()
                            .filter_map(serde_json::Value::as_str)
                            .collect::<Vec<_>>()
                            .join(", "),
                        other => other.to_string(),
                    })
                    .unwrap_or_else(|| field.default_value.clone());
                if field.advanced && !val.is_empty() && val != field.default_value {
                    has_nondefault_advanced = true;
                }
                let state = if val.is_empty() {
                    TextFieldState::new(&field.placeholder)
                } else {
                    TextFieldState::with_value(&field.placeholder, val)
                };
                ws.source_form_fields.insert(field.key.clone(), state);
            }
        }
    }
    ws.source_show_advanced = has_nondefault_advanced;
}

pub(super) fn collect_field_values(
    ws: &BsshWorkspace,
    spec: &ProviderFormSpec,
) -> HashMap<String, String> {
    let mut values = HashMap::new();
    for field in &spec.fields {
        match &field.kind {
            ProviderFieldKind::Bool => {
                let b = current_bool_value(ws, field);
                values.insert(
                    field.key.clone(),
                    if b { "true" } else { "false" }.to_string(),
                );
            }
            ProviderFieldKind::Select(_) => {
                if let Some(val) = current_select_value(ws, spec, &field.key) {
                    values.insert(field.key.clone(), val);
                }
            }
            ProviderFieldKind::Secret => {
                if let Some(state) = ws.source_form_fields.get(&field.key)
                    && !state.value.is_empty()
                {
                    values.insert(field.key.clone(), state.value.clone());
                }
            }
            ProviderFieldKind::Text | ProviderFieldKind::Path | ProviderFieldKind::Number => {
                let val = ws
                    .source_form_fields
                    .get(&field.key)
                    .map(|s| s.value.clone())
                    .unwrap_or_else(|| field.default_value.clone());
                values.insert(field.key.clone(), val);
            }
        }
    }
    values
}

pub(super) fn is_field_visible(
    ws: &BsshWorkspace,
    spec: &ProviderFormSpec,
    field: &ProviderFieldSpec,
) -> bool {
    if let Some(group) = field.auth_group.as_deref() {
        let auth_mode = current_select_value(ws, spec, "auth_mode");
        if auth_mode.as_deref() != Some(group) {
            return false;
        }
    }
    if !field.advanced || is_promoted_tls_field(ws, spec, field) {
        return true;
    }
    ws.source_show_advanced
}

pub(super) fn is_promoted_tls_field(
    ws: &BsshWorkspace,
    spec: &ProviderFormSpec,
    field: &ProviderFieldSpec,
) -> bool {
    let tls_mode = current_select_value(ws, spec, "tls_mode");
    (field.key == "cert_fingerprint" && tls_mode.as_deref() == Some("pin"))
        || (field.key == "ca_cert" && tls_mode.as_deref() == Some("custom_ca"))
}

pub(super) fn current_select_value(
    ws: &BsshWorkspace,
    spec: &ProviderFormSpec,
    key: &str,
) -> Option<String> {
    ws.source_form_selects
        .get(key)
        .filter(|s| !s.is_empty())
        .cloned()
        .or_else(|| {
            spec.fields
                .iter()
                .find(|f| f.key == key)
                .map(|f| f.default_value.clone())
                .filter(|s| !s.is_empty())
        })
}

pub(super) fn current_bool_value(ws: &BsshWorkspace, field: &ProviderFieldSpec) -> bool {
    ws.source_form_bools
        .get(&field.key)
        .copied()
        .unwrap_or_else(|| parse_bool_str(&field.default_value))
}

pub(super) fn is_editable_text_field(kind: &ProviderFieldKind) -> bool {
    matches!(
        kind,
        ProviderFieldKind::Text
            | ProviderFieldKind::Path
            | ProviderFieldKind::Number
            | ProviderFieldKind::Secret
    )
}

fn parse_bool_str(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "true" | "1" | "yes" | "on"
    )
}

pub(super) fn format_refresh_interval(secs: u64) -> String {
    if secs >= 3600 && secs.is_multiple_of(3600) {
        format!("{}h", secs / 3600)
    } else if secs >= 60 && secs.is_multiple_of(60) {
        format!("{}m", secs / 60)
    } else {
        format!("{secs}s")
    }
}

pub(super) fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

pub(super) fn source_kind_label(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Proxmox => "Proxmox",
        SourceKind::Vmware => "VMware",
        SourceKind::Hetzner => "Hetzner",
        SourceKind::DigitalOcean => "DigitalOcean",
        SourceKind::Aws => "AWS",
        SourceKind::Gcp => "GCP",
        SourceKind::Azure => "Azure",
        SourceKind::Kubernetes => "Kubernetes",
        SourceKind::Docker => "Docker",
        SourceKind::Tailscale => "Tailscale",
        SourceKind::SshConfig => "SSH Config",
        SourceKind::Ansible => "Ansible",
        SourceKind::Terraform => "Terraform",
        SourceKind::Team => "Team",
    }
}

pub(super) fn source_kind_short(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Proxmox => "PVE",
        SourceKind::Vmware => "ESXi",
        SourceKind::Hetzner => "HC",
        SourceKind::DigitalOcean => "DO",
        SourceKind::Aws => "AWS",
        SourceKind::Gcp => "GCP",
        SourceKind::Azure => "AZ",
        SourceKind::Kubernetes => "K8s",
        SourceKind::Docker => "DKR",
        SourceKind::Tailscale => "TS",
        SourceKind::SshConfig => "SSH",
        SourceKind::Ansible => "ANS",
        SourceKind::Terraform => "TF",
        SourceKind::Team => "TEAM",
    }
}

pub(super) fn source_kind_accent(kind: SourceKind, tokens: &PaletteTokens) -> Rgba {
    match kind {
        SourceKind::Proxmox | SourceKind::Docker | SourceKind::Tailscale => tokens.accent_sage,
        SourceKind::Vmware | SourceKind::Kubernetes | SourceKind::Gcp | SourceKind::Azure => {
            tokens.accent_steel
        }
        SourceKind::Aws | SourceKind::Terraform | SourceKind::Ansible => tokens.ai_amber,
        SourceKind::Hetzner | SourceKind::DigitalOcean => tokens.status_ok,
        SourceKind::SshConfig | SourceKind::Team => tokens.text_secondary,
    }
}

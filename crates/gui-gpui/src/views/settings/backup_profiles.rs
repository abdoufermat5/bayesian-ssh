//! Connections & Backup settings: SSH config import, JSON export, SQLite backup,
//! environment lifecycle, and keyboard shortcuts overlay trigger.

use bssh_gui_core::events::{OverlayKind, ToastLevel};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, sculpted_card, section_eyebrow, tinted_button,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_backup_card(
    _ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    sculpted_card(tokens)
        .flex()
        .flex_col()
        .p(px(18.0))
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(icon("server", 14.0, tokens.accent_steel))
                .child(section_eyebrow("CONNECTIONS IMPORT, EXPORT & BACKUP", tokens)),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(tokens.text_secondary)
                .child(
                    "Import host aliases from ~/.ssh/config, export the active environment's connections as JSON, or create a snapshot backup of the local SQLite database.",
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(10.0))
                .child(
                    ghost_button(
                        "settings-import-ssh-config",
                        "Import ~/.ssh/config",
                        tokens.accent_sage,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        match this.core.import_ssh_config() {
                            Ok(count) => this.push_toast_with_level(
                                ToastLevel::Success,
                                format!("Imported {count} host(s) from ~/.ssh/config"),
                            ),
                            Err(err) => this.push_toast_with_level(
                                ToastLevel::Error,
                                format!("SSH config import failed: {err}"),
                            ),
                        }
                        cx.notify();
                    })),
                )
                .child(
                    ghost_button(
                        "settings-export-connections-json",
                        "Export Connections JSON",
                        tokens.text_primary,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        match this.core.export_connections_json_file() {
                            Ok(path) => this.push_toast_with_level(
                                ToastLevel::Success,
                                format!("Exported connections to {}", path.display()),
                            ),
                            Err(err) => this.push_toast_with_level(
                                ToastLevel::Error,
                                format!("Export failed: {err}"),
                            ),
                        }
                        cx.notify();
                    })),
                )
                .child(
                    ghost_button(
                        "settings-backup-sqlite-db",
                        "Backup SQLite DB",
                        tokens.accent_steel,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        match this.core.backup_database_file() {
                            Ok(path) => this.push_toast_with_level(
                                ToastLevel::Success,
                                format!("Backed up SQLite DB to {}", path.display()),
                            ),
                            Err(err) => this.push_toast_with_level(
                                ToastLevel::Error,
                                format!("Database backup failed: {err}"),
                            ),
                        }
                        cx.notify();
                    })),
                ),
        )
        .into_any_element()
}

pub(super) fn render_environments_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let mut list = div().flex().flex_col().gap(px(6.0)).w_full();
    for (idx, env) in ws.core.workspaces.iter().enumerate() {
        let name = env.name.clone();
        let can_delete = name != "default" && !env.is_active;

        list = list.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(12.0))
                .py(px(8.0))
                .gap(px(10.0))
                .rounded(px(9.0))
                .bg(tokens.tint(tokens.bg_base, 0.50))
                .border_1()
                .border_color(if env.is_active {
                    tokens.tint(tokens.accent_sage, 0.36)
                } else {
                    tokens.border_subtle
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .min_w_0()
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.text_primary)
                                .child(name.clone()),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.5))
                                .text_color(tokens.text_muted)
                                .child(format!("{} hosts", env.host_count)),
                        )
                        .when(env.is_active, |el| {
                            el.child(pill_chip("ACTIVE", tokens.accent_sage, tokens))
                        }),
                )
                .when(can_delete, |el| {
                    el.child(
                        tinted_button(
                            ("settings-delete-env", idx),
                            "Delete",
                            tokens.status_err,
                            tokens,
                        )
                        .on_click(cx.listener(
                            move |this, _ev, _window, cx| {
                                match this.core.delete_workspace(&name) {
                                    Ok(()) => this.push_toast_with_level(
                                        ToastLevel::Success,
                                        format!("Deleted environment '{name}'"),
                                    ),
                                    Err(err) => this.push_toast_with_level(
                                        ToastLevel::Error,
                                        format!("Failed to delete '{name}': {err}"),
                                    ),
                                }
                                cx.notify();
                            },
                        )),
                    )
                }),
        );
    }

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .p(px(18.0))
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(icon("globe", 14.0, tokens.accent_sage))
                        .child(section_eyebrow("ENVIRONMENTS", tokens)),
                )
                .child(pill_chip(
                    format!("{} total", ws.core.workspaces.len()),
                    tokens.text_secondary,
                    tokens,
                )),
        )
        .child(list)
        .into_any_element()
}

pub(super) fn render_shortcuts_card(
    _ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    sculpted_card(tokens)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .p(px(18.0))
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(icon("zap", 14.0, tokens.accent_sage))
                        .child(section_eyebrow("KEYBOARD SHORTCUTS", tokens)),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(tokens.text_secondary)
                        .child("View all global navigation, terminal, and overlay key bindings."),
                ),
        )
        .child(
            ghost_button(
                "settings-open-shortcuts-overlay",
                "Open Keyboard Shortcuts",
                tokens.text_primary,
                tokens,
            )
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.toggle_overlay(OverlayKind::Shortcuts);
                window.focus(&this.focus_handle, cx);
                cx.notify();
            })),
        )
        .into_any_element()
}

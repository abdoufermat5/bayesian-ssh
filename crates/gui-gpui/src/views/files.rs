//! Dual-pane Glass SFTP Browser view (`WorkspaceMode::Files`, Penpot 04).
//!
//! Local pane <-> Remote pane with transfer actions and bottom Transfer Queue bar.

use bssh_gui_core::events::PqcBadge;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px, relative};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, pqc_badge, primary_cta_button, sculpted_card, section_eyebrow,
    status_dot,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens};

struct FileRow {
    name: &'static str,
    kind: &'static str,
    size: &'static str,
    perms: &'static str,
    mtime: &'static str,
}

const LOCAL_FILES: [FileRow; 6] = [
    FileRow {
        name: "releases/",
        kind: "DIR",
        size: "—",
        perms: "drwxr-xr-x",
        mtime: "2m ago",
    },
    FileRow {
        name: "postgres-tuning.conf",
        kind: "FILE",
        size: "4.2 KB",
        perms: "-rw-r--r--",
        mtime: "18m ago",
    },
    FileRow {
        name: "pg_hba.prod.conf",
        kind: "FILE",
        size: "2.8 KB",
        perms: "-rw-------",
        mtime: "1h ago",
    },
    FileRow {
        name: "runbook-failover.md",
        kind: "FILE",
        size: "11.6 KB",
        perms: "-rw-r--r--",
        mtime: "3h ago",
    },
    FileRow {
        name: "grafana-dash.json",
        kind: "FILE",
        size: "28.4 KB",
        perms: "-rw-r--r--",
        mtime: "1d ago",
    },
    FileRow {
        name: "bssh-deploy.tar.zst",
        kind: "FILE",
        size: "42.1 MB",
        perms: "-rw-r--r--",
        mtime: "2d ago",
    },
];

const REMOTE_FILES: [FileRow; 6] = [
    FileRow {
        name: "conf.d/",
        kind: "DIR",
        size: "—",
        perms: "drwxr-x---",
        mtime: "10m ago",
    },
    FileRow {
        name: "postgresql.conf",
        kind: "FILE",
        size: "29.4 KB",
        perms: "-rw-r-----",
        mtime: "10m ago",
    },
    FileRow {
        name: "pg_hba.conf",
        kind: "FILE",
        size: "5.1 KB",
        perms: "-rw-------",
        mtime: "1h ago",
    },
    FileRow {
        name: "wal_archive/",
        kind: "DIR",
        size: "—",
        perms: "drwxr-x---",
        mtime: "now",
    },
    FileRow {
        name: "pg_stat_snapshot.sql",
        kind: "FILE",
        size: "1.9 KB",
        perms: "-rw-r--r--",
        mtime: "4h ago",
    },
    FileRow {
        name: "backup-2026-12-26.zst",
        kind: "FILE",
        size: "1.8 GB",
        perms: "-rw-------",
        mtime: "6h ago",
    },
];

/// Renders the Dual-Pane Glass SFTP browser and transfer queue.
pub fn render_files(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let remote_host = ws
        .active_session()
        .map(|s| s.title.clone())
        .unwrap_or_else(|| "prod-db-01".to_string());

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(14.0))
        .py(px(6.0))
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_h_0()
                .gap(px(10.0))
                .child(render_sftp_pane(
                    "LOCAL WORKSTATION",
                    "~/ops/postgres",
                    false,
                    &LOCAL_FILES,
                    "Upload ->",
                    "local",
                    tokens,
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .w(px(52.0))
                        .gap(px(8.0))
                        .flex_shrink_0()
                        .child(
                            primary_cta_button("sftp-upload-btn", "->", tokens)
                                .w(px(40.0))
                                .on_click(cx.listener(|this, _ev, _window, cx| {
                                    this.push_toast("Queued SFTP upload to remote host");
                                    cx.notify();
                                })),
                        )
                        .child(
                            ghost_button("sftp-download-btn", "<-", tokens.text_secondary, tokens)
                                .w(px(40.0))
                                .on_click(cx.listener(|this, _ev, _window, cx| {
                                    this.push_toast("Queued SFTP download to local workstation");
                                    cx.notify();
                                })),
                        ),
                )
                .child(render_sftp_pane(
                    &format!("REMOTE · {remote_host}"),
                    "/etc/postgresql/16/main",
                    true,
                    &REMOTE_FILES,
                    "<- Pull",
                    "remote",
                    tokens,
                    cx,
                )),
        )
        .child(render_transfer_queue(tokens))
        .into_any_element()
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal SFTP pane helper mirroring dual-pane layout"
)]
fn render_sftp_pane(
    eyebrow: &str,
    path: &'static str,
    is_remote: bool,
    rows: &[FileRow],
    action_label: &'static str,
    id_ns: &'static str,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let hover_wash = tokens.hover_wash();
    let mut body = div()
        .id(id_ns)
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(10.0))
        .gap(px(3.0))
        .overflow_y_scroll();

    // Column header
    body = body.child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .px(px(8.0))
            .py(px(5.0))
            .text_size(px(10.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(tokens.text_muted)
            .child(div().flex_1().child("NAME"))
            .child(div().w(px(90.0)).child("MODE"))
            .child(div().w(px(68.0)).child("SIZE"))
            .child(div().w(px(64.0)).child("MODIFIED")),
    );

    for (idx, row) in rows.iter().enumerate() {
        let is_dir = row.kind == "DIR";
        let name = row.name;
        body = body.child(
            div()
                .id((id_ns, idx))
                .flex()
                .flex_row()
                .items_center()
                .px(px(8.0))
                .py(px(7.0))
                .rounded(px(7.0))
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.push_toast(format!("{action_label}: {name}"));
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .flex_1()
                        .min_w_0()
                        .child(status_dot(
                            if is_dir {
                                tokens.accent_steel
                            } else {
                                tokens.text_muted
                            },
                            5.0,
                        ))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(11.5))
                                .font_weight(if is_dir {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(if is_dir {
                                    tokens.accent_steel
                                } else {
                                    tokens.text_primary
                                })
                                .truncate()
                                .child(row.name),
                        ),
                )
                .child(
                    div()
                        .w(px(90.0))
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(tokens.text_muted)
                        .child(row.perms),
                )
                .child(
                    div()
                        .w(px(68.0))
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .text_color(tokens.text_secondary)
                        .child(row.size),
                )
                .child(
                    div()
                        .w(px(64.0))
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .text_color(tokens.text_muted)
                        .child(row.mtime),
                ),
        );
    }

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(14.0))
                .py(px(10.0))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(section_eyebrow(
                            if is_remote { "REMOTE" } else { "LOCAL" },
                            tokens,
                        ))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.text_primary)
                                .child(eyebrow.to_string()),
                        ),
                )
                .child(if is_remote {
                    let pq = PqcBadge::PostQuantum {
                        algorithm: "mlkem768x25519-sha256".to_string(),
                    };
                    pqc_badge(&pq, tokens)
                } else {
                    pill_chip("sftp-v6", tokens.text_secondary, tokens).into_any_element()
                }),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(14.0))
                .py(px(7.0))
                .bg(tokens.tint(tokens.bg_base, 0.56))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .text_color(tokens.accent_sage)
                        .child(path),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(tokens.text_muted)
                        .child(format!("{} items", rows.len())),
                ),
        )
        .child(body)
        .into_any_element()
}

fn render_transfer_queue(tokens: &PaletteTokens) -> AnyElement {
    sculpted_card(tokens)
        .flex()
        .flex_col()
        .w_full()
        .p(px(12.0))
        .gap(px(8.0))
        .flex_shrink_0()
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
                        .child(status_dot(tokens.accent_sage, 6.0))
                        .child(section_eyebrow("TRANSFER QUEUE", tokens)),
                )
                .child(pill_chip("1 active · 1 verified", tokens.status_ok, tokens)),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .gap(px(4.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .font_family(FONT_MONO)
                                .text_size(px(11.0))
                                .child(
                                    div()
                                        .text_color(tokens.text_primary)
                                        .child("bssh-deploy.tar.zst -> /opt/bssh/releases/"),
                                )
                                .child(
                                    div()
                                        .text_color(tokens.accent_sage)
                                        .child("74% · 61.2 MB/s · SHA-256"),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(4.0))
                                .rounded_full()
                                .bg(tokens.tint(tokens.text_primary, 0.08))
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(0.74))
                                        .rounded_full()
                                        .bg(tokens.accent_sage),
                                ),
                        ),
                )
                .child(
                    div()
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(8.0))
                        .bg(tokens.tint(tokens.status_ok, 0.12))
                        .border_1()
                        .border_color(tokens.tint(tokens.status_ok, 0.30))
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.status_ok)
                        .child("postgres-tuning.conf · DONE"),
                ),
        )
        .into_any_element()
}

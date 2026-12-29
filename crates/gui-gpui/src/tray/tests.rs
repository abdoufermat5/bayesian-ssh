//! Unit tests for tray snapshot formatting and Linux menu wiring.

use super::*;

#[test]
fn tooltip_idle_shows_title_only() {
    let snapshot = TraySnapshot::default();
    assert_eq!(format_tooltip(&snapshot), "Bayesian SSH");
}

#[test]
fn tooltip_formats_singular_and_plural_counts() {
    let one_session = TraySnapshot {
        session_count: 1,
        ..Default::default()
    };
    assert_eq!(format_tooltip(&one_session), "Bayesian SSH — 1 session");

    let two_sessions_one_tunnel = TraySnapshot {
        session_count: 2,
        tunnel_count: 1,
        ..Default::default()
    };
    assert_eq!(
        format_tooltip(&two_sessions_one_tunnel),
        "Bayesian SSH — 2 sessions · 1 tunnel"
    );

    let tunnels_only = TraySnapshot {
        tunnel_count: 3,
        ..Default::default()
    };
    assert_eq!(format_tooltip(&tunnels_only), "Bayesian SSH — 3 tunnels");
}

#[test]
fn tooltip_includes_ai_active_when_agent_busy() {
    let busy_idle_counts = TraySnapshot {
        agent_busy: true,
        ..Default::default()
    };
    assert_eq!(
        format_tooltip(&busy_idle_counts),
        "Bayesian SSH — AI active"
    );

    let busy_with_sessions = TraySnapshot {
        session_count: 1,
        tunnel_count: 2,
        agent_busy: true,
        ..Default::default()
    };
    assert_eq!(
        format_tooltip(&busy_with_sessions),
        "Bayesian SSH — 1 session · 2 tunnels · AI active"
    );
}

#[test]
fn status_label_formats_counts() {
    let idle = TraySnapshot::default();
    assert_eq!(
        format_status_label(&idle),
        "Sessions: 0 active · Tunnels: 0 active"
    );

    let active = TraySnapshot {
        session_count: 4,
        tunnel_count: 2,
        ..Default::default()
    };
    assert_eq!(
        format_status_label(&active),
        "Sessions: 4 active · Tunnels: 2 active"
    );
}

#[test]
fn window_action_label_reflects_visibility() {
    assert_eq!(format_window_action_label(true), "Show Bayesian SSH");
    assert_eq!(format_window_action_label(false), "Open Bayesian SSH");
}

#[test]
fn escape_menu_label_doubles_underscores() {
    assert_eq!(escape_menu_label("prod_db_01"), "prod__db__01");
    assert_eq!(escape_menu_label("bastion.internal"), "bastion.internal");
}

#[test]
fn recent_hosts_slice_caps_at_six_entries() {
    let hosts: Vec<(Uuid, String)> = (0..10)
        .map(|idx| (Uuid::new_v4(), format!("host-{idx}")))
        .collect();
    let snapshot = TraySnapshot {
        recent_hosts: hosts.clone(),
        ..Default::default()
    };

    let sliced = recent_hosts_slice(&snapshot);
    assert_eq!(sliced.len(), MAX_RECENT_HOSTS);
    assert_eq!(sliced, &hosts[..MAX_RECENT_HOSTS]);
}

#[cfg(target_os = "linux")]
mod linux_tests {
    use ksni::{MenuItem, Tray};
    use tokio::sync::mpsc;
    use uuid::Uuid;

    use crate::tray::linux::BsshTray;
    use crate::tray::{TrayCommand, TraySnapshot};

    #[test]
    fn tray_metadata_and_activate_command() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut tray = BsshTray {
            snapshot: TraySnapshot {
                window_visible: true,
                session_count: 2,
                tunnel_count: 1,
                agent_busy: false,
                recent_hosts: Vec::new(),
            },
            cmd_tx: tx,
        };

        assert_eq!(tray.id(), "bayesian-ssh");
        assert_eq!(tray.title(), "Bayesian SSH");
        assert_eq!(tray.icon_name(), "bayesian-ssh-gpui");

        let tip = tray.tool_tip();
        assert_eq!(tip.icon_name, "bayesian-ssh-gpui");
        assert_eq!(tip.title, "Bayesian SSH — 2 sessions · 1 tunnel");

        tray.activate(0, 0, None);
        assert_eq!(rx.try_recv().ok(), Some(TrayCommand::ToggleOrShowWindow));
    }

    #[test]
    fn menu_structure_and_callbacks_match_snapshot() {
        let host_a = Uuid::new_v4();
        let host_b = Uuid::new_v4();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut tray = BsshTray {
            snapshot: TraySnapshot {
                window_visible: false,
                session_count: 1,
                tunnel_count: 2,
                agent_busy: true,
                recent_hosts: vec![
                    (host_a, "prod_db_01".to_string()),
                    (host_b, "edge.example.com".to_string()),
                ],
            },
            cmd_tx: tx,
        };

        let items = tray.menu();
        assert_eq!(items.len(), 9);

        match &items[0] {
            MenuItem::Standard(item) => {
                assert_eq!(item.label, "Open Bayesian SSH");
                assert!(item.enabled);
                (item.activate)(&mut tray, None);
            }
            other => panic!("expected Standard item at index 0, got {other:?}"),
        }
        assert_eq!(rx.try_recv().ok(), Some(TrayCommand::ShowWindow));

        match &items[1] {
            MenuItem::Standard(item) => {
                assert_eq!(item.label, "New Local Shell");
                (item.activate)(&mut tray, None);
            }
            other => panic!("expected Standard item at index 1, got {other:?}"),
        }
        assert_eq!(rx.try_recv().ok(), Some(TrayCommand::NewLocalShell));

        assert!(matches!(items[2], MenuItem::Separator));

        match &items[3] {
            MenuItem::Standard(item) => {
                assert_eq!(item.label, "Sessions: 1 active · Tunnels: 2 active");
                assert!(!item.enabled);
            }
            other => panic!("expected disabled status item at index 3, got {other:?}"),
        }

        match &items[4] {
            MenuItem::Submenu(sub) => {
                assert_eq!(sub.label, "Recent Hosts");
                assert_eq!(sub.submenu.len(), 2);
                match &sub.submenu[0] {
                    MenuItem::Standard(host_item) => {
                        assert_eq!(host_item.label, "prod__db__01");
                        (host_item.activate)(&mut tray, None);
                    }
                    other => panic!("expected Standard submenu item, got {other:?}"),
                }
            }
            other => panic!("expected Submenu at index 4, got {other:?}"),
        }
        assert_eq!(rx.try_recv().ok(), Some(TrayCommand::ConnectHost(host_a)));

        match &items[5] {
            MenuItem::Standard(item) => {
                assert_eq!(item.label, "Pause AI Agent");
                (item.activate)(&mut tray, None);
            }
            other => panic!("expected Pause AI Agent item at index 5, got {other:?}"),
        }
        assert_eq!(rx.try_recv().ok(), Some(TrayCommand::StopActiveAgent));

        assert!(matches!(items[6], MenuItem::Separator));

        match &items[7] {
            MenuItem::Standard(item) => {
                assert_eq!(item.label, "Settings");
                (item.activate)(&mut tray, None);
            }
            other => panic!("expected Settings item at index 7, got {other:?}"),
        }
        assert_eq!(rx.try_recv().ok(), Some(TrayCommand::OpenSettings));

        match &items[8] {
            MenuItem::Standard(item) => {
                assert_eq!(item.label, "Quit");
                (item.activate)(&mut tray, None);
            }
            other => panic!("expected Quit item at index 8, got {other:?}"),
        }
        assert_eq!(rx.try_recv().ok(), Some(TrayCommand::Quit));
    }

    #[test]
    fn menu_omits_optional_items_when_idle_and_no_hosts() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let tray = BsshTray {
            snapshot: TraySnapshot {
                window_visible: true,
                session_count: 0,
                tunnel_count: 0,
                agent_busy: false,
                recent_hosts: Vec::new(),
            },
            cmd_tx: tx,
        };

        let items = tray.menu();
        // Show, New Local Shell, Sep, Status, Sep, Settings, Quit
        assert_eq!(items.len(), 7);
        assert!(matches!(&items[0], MenuItem::Standard(i) if i.label == "Show Bayesian SSH"));
        assert!(matches!(items[4], MenuItem::Separator));
        assert!(matches!(&items[5], MenuItem::Standard(i) if i.label == "Settings"));
        assert!(matches!(&items[6], MenuItem::Standard(i) if i.label == "Quit"));
    }
}

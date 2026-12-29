//! Freedesktop / Linux StatusNotifierItem system tray integration powered by pure-Rust `ksni`.
//!
//! Runs the D-Bus StatusNotifierItem service on a dedicated background thread with its own
//! single-threaded Tokio runtime so callers on GPUI's main thread never require an ambient
//! Tokio runtime and never block UI rendering. On non-Linux platforms, [`TrayHandle`] compiles
//! as a clean no-op stub.

use uuid::Uuid;

/// Stable StatusNotifierItem identifier for Bayesian SSH.
pub const TRAY_ID: &str = "bayesian-ssh";
/// Human-readable tray title shown by desktop environments.
pub const TRAY_TITLE: &str = "Bayesian SSH";
/// Freedesktop hicolor icon name installed by the Linux package.
pub const TRAY_ICON_NAME: &str = "bayesian-ssh-gpui";
/// Maximum number of recent host entries displayed in the tray submenu.
const MAX_RECENT_HOSTS: usize = 6;

/// Commands emitted by user interactions with the system tray icon or menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayCommand {
    /// Bring the main window to the foreground (or unhide it).
    ShowWindow,
    /// Toggle window visibility or raise the main window on primary tray activation.
    ToggleOrShowWindow,
    /// Open a new local shell session.
    NewLocalShell,
    /// Initiate a connection to the host identified by its UUID.
    ConnectHost(Uuid),
    /// Pause or stop the currently running AI agent.
    StopActiveAgent,
    /// Open the application settings view.
    OpenSettings,
    /// Quit the application cleanly.
    Quit,
}

/// Immutable snapshot of application state rendered in the tray tooltip and context menu.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TraySnapshot {
    /// Whether the main application window is currently visible.
    pub window_visible: bool,
    /// Number of active terminal/SSH sessions.
    pub session_count: usize,
    /// Number of active port-forwarding tunnels.
    pub tunnel_count: usize,
    /// Whether an AI agent task is currently executing.
    pub agent_busy: bool,
    /// Most recently used hosts as `(host_id, display_label)` pairs.
    pub recent_hosts: Vec<(Uuid, String)>,
}

/// Formats the concise tooltip summary shown when hovering over the tray icon.
#[must_use]
pub fn format_tooltip(snapshot: &TraySnapshot) -> String {
    let mut parts = Vec::with_capacity(3);
    if snapshot.session_count > 0 {
        let noun = if snapshot.session_count == 1 {
            "session"
        } else {
            "sessions"
        };
        parts.push(format!("{} {noun}", snapshot.session_count));
    }
    if snapshot.tunnel_count > 0 {
        let noun = if snapshot.tunnel_count == 1 {
            "tunnel"
        } else {
            "tunnels"
        };
        parts.push(format!("{} {noun}", snapshot.tunnel_count));
    }
    if snapshot.agent_busy {
        parts.push("AI active".to_string());
    }

    if parts.is_empty() {
        TRAY_TITLE.to_string()
    } else {
        format!("{TRAY_TITLE} — {}", parts.join(" · "))
    }
}

/// Formats the disabled status summary row in the tray context menu.
#[must_use]
pub fn format_status_label(snapshot: &TraySnapshot) -> String {
    format!(
        "Sessions: {} active · Tunnels: {} active",
        snapshot.session_count, snapshot.tunnel_count
    )
}

/// Formats the primary window-action label based on whether the window is visible.
#[must_use]
pub(crate) fn format_window_action_label(window_visible: bool) -> &'static str {
    if window_visible {
        "Show Bayesian SSH"
    } else {
        "Open Bayesian SSH"
    }
}

/// Escapes underscores for DBusMenu labels so literal underscores are not consumed as mnemonics.
#[must_use]
pub(crate) fn escape_menu_label(label: &str) -> String {
    label.replace('_', "__")
}

/// Selects the bounded slice of recent hosts shown in the tray submenu.
#[must_use]
pub(crate) fn recent_hosts_slice(snapshot: &TraySnapshot) -> &[(Uuid, String)] {
    let len = snapshot.recent_hosts.len().min(MAX_RECENT_HOSTS);
    &snapshot.recent_hosts[..len]
}

#[cfg(target_os = "linux")]
mod platform {
    use std::sync::mpsc as std_mpsc;
    use std::thread;
    use std::time::Duration;

    use ksni::TrayMethods;
    use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

    use super::{
        TRAY_ICON_NAME, TRAY_ID, TRAY_TITLE, TrayCommand, TraySnapshot, escape_menu_label,
        format_status_label, format_tooltip, format_window_action_label, recent_hosts_slice,
    };

    /// Maximum time to wait for initial D-Bus StatusNotifierItem registration during startup.
    const SPAWN_TIMEOUT: Duration = Duration::from_secs(3);
    /// Maximum time `shutdown()` waits for clean D-Bus unregistration before returning.
    const SHUTDOWN_TIMEOUT: Duration = Duration::from_millis(250);

    enum ControlMessage {
        Update(TraySnapshot),
        Shutdown(Option<std_mpsc::SyncSender<()>>),
    }

    struct BsshTray {
        snapshot: TraySnapshot,
        cmd_tx: UnboundedSender<TrayCommand>,
    }

    impl BsshTray {
        fn send_command(&self, command: TrayCommand) {
            let _ = self.cmd_tx.send(command);
        }
    }

    impl ksni::Tray for BsshTray {
        fn id(&self) -> String {
            TRAY_ID.to_string()
        }

        fn title(&self) -> String {
            TRAY_TITLE.to_string()
        }

        fn icon_name(&self) -> String {
            TRAY_ICON_NAME.to_string()
        }

        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip {
                icon_name: TRAY_ICON_NAME.to_string(),
                icon_pixmap: Vec::new(),
                title: format_tooltip(&self.snapshot),
                description: String::new(),
            }
        }

        fn activate(&mut self, _x: i32, _y: i32, _xdg_token: Option<String>) {
            self.send_command(TrayCommand::ToggleOrShowWindow);
        }

        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            use ksni::menu::{MenuItem, StandardItem, Submenu};

            let mut items: Vec<MenuItem<Self>> = Vec::with_capacity(9);

            // 1. Primary Show/Open Window item
            items.push(
                StandardItem {
                    label: format_window_action_label(self.snapshot.window_visible).to_string(),
                    activate: Box::new(|this: &mut Self, _| {
                        this.send_command(TrayCommand::ShowWindow);
                    }),
                    ..Default::default()
                }
                .into(),
            );

            // 2. New Local Shell
            items.push(
                StandardItem {
                    label: "New Local Shell".to_string(),
                    activate: Box::new(|this: &mut Self, _| {
                        this.send_command(TrayCommand::NewLocalShell);
                    }),
                    ..Default::default()
                }
                .into(),
            );

            // 3. Separator
            items.push(MenuItem::Separator);

            // 4. Disabled status item
            items.push(
                StandardItem {
                    label: format_status_label(&self.snapshot),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );

            // 5. Recent Hosts submenu (when non-empty, up to MAX_RECENT_HOSTS entries)
            let recent = recent_hosts_slice(&self.snapshot);
            if !recent.is_empty() {
                let submenu = recent
                    .iter()
                    .map(|(host_id, label)| {
                        let host_id = *host_id;
                        StandardItem {
                            label: escape_menu_label(label),
                            activate: Box::new(move |this: &mut Self, _| {
                                this.send_command(TrayCommand::ConnectHost(host_id));
                            }),
                            ..Default::default()
                        }
                        .into()
                    })
                    .collect();

                items.push(
                    Submenu {
                        label: "Recent Hosts".to_string(),
                        submenu,
                        ..Default::default()
                    }
                    .into(),
                );
            }

            // 6. Conditional AI Agent pause item
            if self.snapshot.agent_busy {
                items.push(
                    StandardItem {
                        label: "Pause AI Agent".to_string(),
                        activate: Box::new(|this: &mut Self, _| {
                            this.send_command(TrayCommand::StopActiveAgent);
                        }),
                        ..Default::default()
                    }
                    .into(),
                );
            }

            // 7. Separator
            items.push(MenuItem::Separator);

            // 8. Settings
            items.push(
                StandardItem {
                    label: "Settings".to_string(),
                    activate: Box::new(|this: &mut Self, _| {
                        this.send_command(TrayCommand::OpenSettings);
                    }),
                    ..Default::default()
                }
                .into(),
            );

            // 9. Quit
            items.push(
                StandardItem {
                    label: "Quit".to_string(),
                    activate: Box::new(|this: &mut Self, _| {
                        this.send_command(TrayCommand::Quit);
                    }),
                    ..Default::default()
                }
                .into(),
            );

            items
        }
    }

    /// Handle to the running Linux StatusNotifierItem system tray service.
    #[derive(Debug)]
    pub struct TrayHandle {
        ctrl_tx: UnboundedSender<ControlMessage>,
    }

    impl TrayHandle {
        /// Spawns the DBus StatusNotifierItem tray icon on a background thread/runtime.
        /// Returns `(handle, receiver)` on Linux when DBus tray registration succeeds,
        /// or `None` gracefully (logging a warning) if headless / no DBus session bus.
        pub fn spawn(initial: TraySnapshot) -> Option<(Self, UnboundedReceiver<TrayCommand>)> {
            let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
            let (ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
            let (ready_tx, ready_rx) = std_mpsc::sync_channel::<Result<(), String>>(1);

            let spawn_result =
                thread::Builder::new()
                    .name("bssh-tray".to_string())
                    .spawn(move || {
                        run_tray_thread(initial, cmd_tx, ctrl_rx, ready_tx);
                    });

            if let Err(err) = spawn_result {
                tracing::warn!(
                    error = %err,
                    "failed to spawn system tray thread; continuing without tray icon"
                );
                return None;
            }

            match ready_rx.recv_timeout(SPAWN_TIMEOUT) {
                Ok(Ok(())) => Some((Self { ctrl_tx }, cmd_rx)),
                Ok(Err(reason)) => {
                    tracing::warn!(
                        reason = %reason,
                        "system tray unavailable; continuing without tray icon"
                    );
                    None
                }
                Err(std_mpsc::RecvTimeoutError::Timeout) => {
                    tracing::warn!(
                        timeout_secs = SPAWN_TIMEOUT.as_secs(),
                        "timed out waiting for DBus StatusNotifierItem registration; continuing without tray icon"
                    );
                    let _ = ctrl_tx.send(ControlMessage::Shutdown(None));
                    None
                }
                Err(std_mpsc::RecvTimeoutError::Disconnected) => {
                    tracing::warn!(
                        "system tray thread exited before registration completed; continuing without tray icon"
                    );
                    None
                }
            }
        }

        /// Updates the tray tooltip and context menu snapshot without blocking the UI thread.
        pub fn update_snapshot(&self, snapshot: TraySnapshot) {
            let _ = self.ctrl_tx.send(ControlMessage::Update(snapshot));
        }

        /// Shuts down the tray icon cleanly on application exit.
        pub fn shutdown(&self) {
            let (ack_tx, ack_rx) = std_mpsc::sync_channel(1);
            if self
                .ctrl_tx
                .send(ControlMessage::Shutdown(Some(ack_tx)))
                .is_ok()
            {
                let _ = ack_rx.recv_timeout(SHUTDOWN_TIMEOUT);
            }
        }
    }

    impl Drop for TrayHandle {
        fn drop(&mut self) {
            // Non-blocking best-effort cleanup if `shutdown()` was not called explicitly.
            let _ = self.ctrl_tx.send(ControlMessage::Shutdown(None));
        }
    }

    fn run_tray_thread(
        initial: TraySnapshot,
        cmd_tx: UnboundedSender<TrayCommand>,
        mut ctrl_rx: UnboundedReceiver<ControlMessage>,
        ready_tx: std_mpsc::SyncSender<Result<(), String>>,
    ) {
        let runtime = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(err) => {
                let _ = ready_tx.send(Err(format!("failed to build tray tokio runtime: {err}")));
                return;
            }
        };

        runtime.block_on(async move {
            let mut last_snapshot = initial.clone();
            let tray = BsshTray {
                snapshot: initial,
                cmd_tx,
            };

            let handle = match tray.spawn().await {
                Ok(handle) => {
                    let _ = ready_tx.send(Ok(()));
                    handle
                }
                Err(err) => {
                    let _ = ready_tx.send(Err(err.to_string()));
                    return;
                }
            };

            while let Some(msg) = ctrl_rx.recv().await {
                match msg {
                    ControlMessage::Update(mut snapshot) => {
                        // Coalesce queued snapshot updates so rapid UI refreshes emit one D-Bus update.
                        while let Ok(next) = ctrl_rx.try_recv() {
                            match next {
                                ControlMessage::Update(newer) => snapshot = newer,
                                ControlMessage::Shutdown(ack) => {
                                    handle.shutdown().await;
                                    if let Some(tx) = ack {
                                        let _ = tx.send(());
                                    }
                                    return;
                                }
                            }
                        }

                        if snapshot == last_snapshot {
                            continue;
                        }
                        last_snapshot = snapshot.clone();

                        let updated = handle
                            .update(|tray: &mut BsshTray| {
                                tray.snapshot = snapshot;
                            })
                            .await;
                        if updated.is_none() {
                            break;
                        }
                    }
                    ControlMessage::Shutdown(ack) => {
                        handle.shutdown().await;
                        if let Some(tx) = ack {
                            let _ = tx.send(());
                        }
                        return;
                    }
                }
            }

            handle.shutdown().await;
        });
    }

    #[cfg(test)]
    mod tests {
        use ksni::{MenuItem, Tray};
        use tokio::sync::mpsc;
        use uuid::Uuid;

        use super::{BsshTray, TrayCommand, TraySnapshot};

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
}

#[cfg(not(target_os = "linux"))]
mod platform {
    use tokio::sync::mpsc::UnboundedReceiver;

    use super::{TrayCommand, TraySnapshot};

    /// No-op system tray handle on non-Linux platforms.
    #[derive(Debug)]
    pub struct TrayHandle;

    impl TrayHandle {
        /// Returns `None` on non-Linux platforms where the Linux StatusNotifierItem tray is unused.
        pub fn spawn(_initial: TraySnapshot) -> Option<(Self, UnboundedReceiver<TrayCommand>)> {
            None
        }

        /// No-op on non-Linux platforms.
        pub fn update_snapshot(&self, _snapshot: TraySnapshot) {}

        /// No-op on non-Linux platforms.
        pub fn shutdown(&self) {}
    }
}

pub use platform::TrayHandle;

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<TrayHandle>();
    assert_send_sync::<TrayCommand>();
    assert_send_sync::<TraySnapshot>();
};

#[cfg(test)]
mod tests {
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
}

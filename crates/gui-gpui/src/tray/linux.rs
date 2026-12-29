//! Linux StatusNotifierItem implementation backed by pure-Rust `ksni`.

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

pub(super) struct BsshTray {
    pub(super) snapshot: TraySnapshot,
    pub(super) cmd_tx: UnboundedSender<TrayCommand>,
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

        let spawn_result = thread::Builder::new()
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

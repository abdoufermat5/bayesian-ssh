//! Freedesktop / Linux StatusNotifierItem system tray integration powered by pure-Rust `ksni`.
//!
//! Runs the D-Bus StatusNotifierItem service on a dedicated background thread with its own
//! single-threaded Tokio runtime so callers on GPUI's main thread never require an ambient
//! Tokio runtime and never block UI rendering. On non-Linux platforms, [`TrayHandle`] compiles
//! as a clean no-op stub.

use uuid::Uuid;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::TrayHandle;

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

#[cfg(not(target_os = "linux"))]
pub use platform::TrayHandle;

#[cfg(test)]
mod tests;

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

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<TrayHandle>();
    assert_send_sync::<TrayCommand>();
    assert_send_sync::<TraySnapshot>();
};

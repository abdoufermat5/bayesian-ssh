//! Bayesian SSH v3 native GPU-accelerated SSH workstation (`gpui`).

pub mod app;
pub mod assets;
pub mod components;
pub mod theme_bridge;
pub mod tray;
pub mod views;

pub use app::{
    BsshWorkspace, CloseActiveSession, CloseOverlay, CopyTerminalSelection, DetachActiveSession,
    ModeAiJail, ModeCanvas, ModeFiles, ModeFleet, ModeFocus, ModeReplay, ModeSettings, ModeTrust,
    NewLocalShell, PasteToTerminal, ToggleSidebar, ToggleSpotlight, bind_workspace_keys,
};
pub use assets::{EmbeddedAssets, register_embedded_fonts};
pub use components::window_chrome::client_window_options;
pub use theme_bridge::{PaletteTokens, PqcPolicy, THEME_CHOICES, to_gpui, to_hsla};
pub use tray::{TrayCommand, TrayHandle, TraySnapshot};

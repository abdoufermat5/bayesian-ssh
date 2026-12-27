//! Bayesian SSH v3 native GPU-accelerated Spatial Canvas workstation (`gpui`).

pub mod app;
pub mod components;
pub mod theme_bridge;
pub mod views;

pub use app::{
    BsshWorkspace, CloseOverlay, ModeAiJail, ModeCanvas, ModeFiles, ModeFleet, ModeFocus,
    ModeReplay, ModeSettings, ModeTrust, ToggleSpotlight, bind_workspace_keys,
};
pub use theme_bridge::{PaletteTokens, PqcPolicy, THEME_CHOICES, to_gpui, to_hsla};

//! Global workspace GPUI actions, default keyboard bindings, and terminal selection alias.

use bssh_gui_core::terminal::GridPoint;
use gpui::{App, KeyBinding, actions};
use uuid::Uuid;

actions!(
    bssh,
    [
        ToggleSpotlight,
        ToggleAiAssistant,
        ToggleSidebar,
        NewLocalShell,
        CloseActiveSession,
        DetachActiveSession,
        CopyTerminalSelection,
        PasteToTerminal,
        FindInTerminal,
        SelectAllTerminal,
        ClearTerminalScrollback,
        ZoomInTerminal,
        ZoomOutTerminal,
        ResetZoomTerminal,
        ModeFocus,
        ModeCanvas,
        ModeFleet,
        ModeFiles,
        ModeTrust,
        ModeAiJail,
        ModeReplay,
        ModeScheduler,
        ModeSettings,
        CloseOverlay,
    ]
);

/// Registers global keyboard shortcuts for the desktop SSH workstation.
pub fn bind_workspace_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-k", ToggleSpotlight, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-shift-p", ToggleSpotlight, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-shift-i", ToggleAiAssistant, Some("BsshWorkspace")),
        KeyBinding::new("cmd-shift-i", ToggleAiAssistant, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-shift-b", ToggleSidebar, Some("BsshWorkspace")),
        KeyBinding::new("cmd-b", ToggleSidebar, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-shift-t", NewLocalShell, Some("BsshWorkspace")),
        KeyBinding::new("cmd-t", NewLocalShell, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-shift-w", CloseActiveSession, Some("BsshWorkspace")),
        KeyBinding::new("cmd-w", CloseActiveSession, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-shift-d", DetachActiveSession, Some("BsshWorkspace")),
        KeyBinding::new("cmd-shift-d", DetachActiveSession, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-shift-c", CopyTerminalSelection, Some("BsshWorkspace")),
        KeyBinding::new("cmd-c", CopyTerminalSelection, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-shift-v", PasteToTerminal, Some("BsshWorkspace")),
        KeyBinding::new("cmd-v", PasteToTerminal, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-shift-f", FindInTerminal, Some("BsshWorkspace")),
        KeyBinding::new("cmd-f", FindInTerminal, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-shift-a", SelectAllTerminal, Some("BsshWorkspace")),
        KeyBinding::new("cmd-a", SelectAllTerminal, Some("BsshWorkspace")),
        KeyBinding::new(
            "ctrl-shift-k",
            ClearTerminalScrollback,
            Some("BsshWorkspace"),
        ),
        KeyBinding::new(
            "cmd-shift-k",
            ClearTerminalScrollback,
            Some("BsshWorkspace"),
        ),
        KeyBinding::new("ctrl-=", ZoomInTerminal, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-+", ZoomInTerminal, Some("BsshWorkspace")),
        KeyBinding::new("cmd-=", ZoomInTerminal, Some("BsshWorkspace")),
        KeyBinding::new("cmd-+", ZoomInTerminal, Some("BsshWorkspace")),
        KeyBinding::new("ctrl--", ZoomOutTerminal, Some("BsshWorkspace")),
        KeyBinding::new("cmd--", ZoomOutTerminal, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-0", ResetZoomTerminal, Some("BsshWorkspace")),
        KeyBinding::new("cmd-0", ResetZoomTerminal, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-1", ModeFocus, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-2", ModeCanvas, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-3", ModeFleet, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-4", ModeFiles, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-5", ModeTrust, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-6", ModeAiJail, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-7", ModeReplay, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-8", ModeScheduler, Some("BsshWorkspace")),
        KeyBinding::new("ctrl-,", ModeSettings, Some("BsshWorkspace")),
        KeyBinding::new("escape", CloseOverlay, Some("BsshWorkspace")),
    ]);
}

/// `(session_id, start, end)` grid-absolute coordinates for active terminal text selection.
pub type TermSelection = (Uuid, GridPoint, GridPoint);

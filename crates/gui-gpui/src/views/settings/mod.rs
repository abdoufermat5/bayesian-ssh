//! Settings view (`WorkspaceMode::Settings`).
//!
//! Linear/Zed-inspired settings workspace split across:
//! - `appearance`: Live 5-theme palette, typography, GPU effects, and default mux mode
//! - `security`: Post-Quantum Cryptography transport policy
//! - `llm`: AI Synthesis LLM provider configuration (local Ollama / BYOK env vars)

mod appearance;
mod llm;
mod security;

use gpui::{AnyElement, Context, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::theme_bridge::PaletteTokens;

/// Renders the live theme picker, typography/GPU controls, mux mode, PQC policy, and LLM settings.
pub fn render_settings(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    div()
        .id("settings-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(18.0))
        .py(px(10.0))
        .gap(px(14.0))
        .overflow_y_scroll()
        .child(appearance::render_theme_card(ws, tokens, cx))
        .child(appearance::render_typography_and_effects_card(
            ws, tokens, cx,
        ))
        .child(security::render_security_card(ws, tokens, cx))
        .child(llm::render_llm_provider_card(ws, tokens, cx))
        .into_any_element()
}

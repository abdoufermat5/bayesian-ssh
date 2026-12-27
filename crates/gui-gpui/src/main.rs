//! Binary entrypoint for Bayesian SSH v3 (`bayesian-ssh-gpui`).
//!
//! Note: `gpui 0.3.0` delegates platform initialization to `gpui_platform::application()`.
//! Ensure `gpui-platform = "0.3.0"` is enabled in `crates/gui-gpui/Cargo.toml` before building.

use bayesian_ssh_gpui::{BsshWorkspace, bind_workspace_keys};
use bssh_gui_core::app_core::AppCore;
use gpui::{
    App, Bounds, TitlebarOptions, WindowBackgroundAppearance, WindowBounds, WindowOptions,
    prelude::*, px, size,
};
use tracing_subscriber::EnvFilter;

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,bayesian_ssh_gpui=debug")),
        )
        .init();

    let boot_blur = AppCore::bootstrap().effects.window_blur;
    let window_background = if boot_blur {
        WindowBackgroundAppearance::Blurred
    } else {
        WindowBackgroundAppearance::Opaque
    };

    gpui_platform::application().run(move |cx: &mut App| {
        bind_workspace_keys(cx);

        let bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(1080.0), px(680.0))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Bayesian SSH v3".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                window_background,
                app_id: Some("dev.bayesian.ssh.v3".to_string()),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| BsshWorkspace::new(window, cx)),
        )
        .detach_and_log_err(cx);

        cx.activate(true);
    });
}

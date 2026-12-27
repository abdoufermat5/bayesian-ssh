//! Binary entrypoint for Bayesian SSH v3 (`bayesian-ssh-gpui`).

use bayesian_ssh_gpui::{BsshWorkspace, bind_workspace_keys};
use gpui::{
    App, Bounds, TitlebarOptions, WindowBackgroundAppearance, WindowBounds, WindowOptions,
    prelude::*, px, size,
};
use tracing_subscriber::EnvFilter;

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("warn,bayesian_ssh_gpui=info")),
        )
        .init();

    gpui_platform::application().run(move |cx: &mut App| {
        bind_workspace_keys(cx);

        let bounds = Bounds::centered(None, size(px(1400.0), px(880.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(960.0), px(620.0))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Bayesian SSH".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                window_background: WindowBackgroundAppearance::Opaque,
                app_id: Some("dev.bayesian.ssh.v3".to_string()),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| BsshWorkspace::new(window, cx)),
        )
        .detach_and_log_err(cx);

        cx.activate(true);
    });
}

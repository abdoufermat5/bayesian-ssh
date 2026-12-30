use std::io::IsTerminal;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use indicatif::{ProgressBar, ProgressStyle};
use tracing::info;

use crate::cli::utils::{format_bytes, resolve_connection};
use crate::config::AppConfig;
use crate::services::{SshService, TransferService};
use crate::ui::{Glyph, Style, Tone};

/// The `bssh download` arguments.
pub struct DownloadArgs {
    pub target: String,
    pub remote: String,
    pub local: PathBuf,
    pub recursive: bool,
}

pub async fn execute_download(args: DownloadArgs, config: AppConfig) -> Result<()> {
    let style = Style::terminal();
    let err_style = Style::stderr();
    let DownloadArgs {
        target,
        remote,
        local,
        recursive,
    } = args;
    let ssh_service = SshService::new(config.clone())?;
    let connection = resolve_connection(&ssh_service, &target, "download", true, &config).await?;
    ssh_service.confirm_pending_change(&connection)?;

    let transfer = TransferService::new(config)?;
    let arrow = style.glyph(Glyph::Arrow);

    // When SFTP is unavailable (e.g. interactive bastion + Kerberos), use SCP.
    if !transfer.has_sftp(&connection) {
        info!("SFTP unavailable for this connection, falling back to SCP");
        transfer
            .scp_download(&connection, &remote, &local, recursive)
            .await?;
        println!(
            "{} Downloaded {}:{remote} {arrow} {} {}",
            style.mark(Glyph::Ok),
            connection.host,
            local.display(),
            style.paint(Tone::Dim, "(via SCP)")
        );
        return Ok(());
    }

    if recursive {
        let bar = progress_bar(BarStyle::Throughput);
        bar.set_message("downloading");
        let progress: crate::services::transfer::ProgressFn = {
            let bar = bar.clone();
            Box::new(move |done, _total| {
                bar.set_position(done);
                bar.set_message(format!("{} downloaded", format_bytes(done)));
            })
        };
        let (files, bytes) = transfer
            .download_recursive(&connection, &remote, &local, Some(&progress))
            .await?;
        bar.finish_with_message(format!(
            "{} {files} files, {}",
            err_style.mark(Glyph::Ok),
            format_bytes(bytes)
        ));
        println!(
            "{} Downloaded {}:{remote} {arrow} {} {}",
            style.mark(Glyph::Ok),
            connection.host,
            local.display(),
            style.paint(
                Tone::Dim,
                &format!("({files} files, {})", format_bytes(bytes))
            )
        );
    } else {
        let bar = progress_bar(BarStyle::Sized);
        bar.set_message("downloading");
        let progress: crate::services::transfer::ProgressFn = {
            let bar = bar.clone();
            Box::new(move |done, total| {
                if let Some(total) = total {
                    bar.set_length(total);
                }
                bar.set_position(done);
            })
        };
        let read = transfer
            .download(&connection, &remote, &local, Some(progress))
            .await?;
        bar.finish_with_message(format!(
            "{} {}",
            err_style.mark(Glyph::Ok),
            format_bytes(read)
        ));
        info!("download complete: {read} bytes");
        println!(
            "{} Downloaded {}:{remote} {arrow} {} {}",
            style.mark(Glyph::Ok),
            connection.host,
            local.display(),
            style.paint(Tone::Dim, &format!("({})", format_bytes(read)))
        );
    }
    Ok(())
}

/// How a download's progress is drawn.
enum BarStyle {
    /// Bytes and rate only: the total is unknown up front (recursive downloads).
    Throughput,
    /// Bar with total and ETA.
    Sized,
}

/// A progress bar for a single download; hidden when stderr is not a TTY.
fn progress_bar(style: BarStyle) -> ProgressBar {
    if !std::io::stderr().is_terminal() {
        return ProgressBar::hidden();
    }
    let template = match style {
        BarStyle::Sized => {
            "{spinner} {bar:30} {bytes:>10}/{total_bytes:<10} \
         {binary_bytes_per_sec:>12} ETA {eta:>6} {msg}"
        }
        BarStyle::Throughput => "{spinner} {bytes:>10} {binary_bytes_per_sec:>12} {msg}",
    };
    let bar = ProgressBar::new(0);
    let mut pb_style = ProgressStyle::with_template(template).expect("valid indicatif template");
    if !Style::stderr().unicode {
        pb_style = pb_style
            .tick_strings(&["-", "\\", "|", "/", "*"])
            .progress_chars("=>-");
    }
    bar.set_style(pb_style);
    bar.enable_steady_tick(Duration::from_millis(100));
    bar
}

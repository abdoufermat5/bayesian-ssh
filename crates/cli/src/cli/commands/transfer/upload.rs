use std::collections::HashMap;
use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Result, bail};
use indicatif::{MultiProgress, ProgressBar, ProgressStyle};
use uuid::Uuid;

use crate::cli::utils::{format_bytes, format_elapsed, resolve_connection};
use crate::config::AppConfig;
use crate::errors::SilentExit;
use crate::models::Connection;
use crate::services::SshService;
use crate::services::upload::{
    HostUploadResult, UploadEvent, UploadEventFn, UploadRequest, local_basename, local_stats,
    resolve_remote_path, upload_to_hosts,
};
use crate::ui::{Glyph, KvList, Style, Table, Tone, heading};

// ─────────────────────────────────────────────────────────────────────────────
// Pure argument parsing (unit-tested)
// ─────────────────────────────────────────────────────────────────────────────

/// Parsed positional/flag layout for `bssh upload`.
#[derive(Debug, PartialEq, Eq)]
pub struct UploadArgs {
    /// Resolved target specs (comma-split); empty when `--all`/`--tag` is used.
    pub targets: Vec<String>,
    pub local: PathBuf,
    pub remote: String,
}

/// Split a comma-separated target list, trimming blanks.
pub fn split_targets(spec: &str) -> Vec<String> {
    spec.split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect()
}

/// Which hosts `bssh upload` sends to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostSelector {
    /// Hosts listed in the first positional argument.
    Named,
    /// Every saved connection (`--all`).
    All,
    /// Every connection carrying this tag (`--tag`).
    Tag(String),
}

impl HostSelector {
    /// Maps the mutually exclusive `--all` / `--tag` flags; `--all` wins if both were set.
    pub fn from_flags(all: bool, tag: Option<String>) -> Self {
        if all {
            Self::All
        } else if let Some(tag) = tag {
            Self::Tag(tag)
        } else {
            Self::Named
        }
    }
}

/// Transfer flags of `bssh upload`.
pub struct UploadOptions {
    pub dry_run: bool,
    /// Maximum number of hosts uploaded to concurrently.
    pub parallel: usize,
    /// Byte offset to resume from (single host only).
    pub offset: u64,
    /// Remote file permissions.
    pub mode: u32,
    pub recursive: bool,
}

/// Everything `bssh upload` was given on the command line.
pub struct UploadCommand {
    /// `[TARGETS] LOCAL REMOTE`, as typed.
    pub positional: Vec<String>,
    pub selector: HostSelector,
    pub options: UploadOptions,
}

/// Interpret the 2-or-3 positional arguments together with `--all`/`--tag`.
///
/// With `--all`/`--tag`, exactly two positionals (`LOCAL REMOTE`) are expected.
/// Otherwise three (`TARGETS LOCAL REMOTE`), where `TARGETS` is a
/// comma-separated list of names/aliases/hosts.
pub fn parse_upload_args(raw: &[String], selector: &HostSelector) -> Result<UploadArgs> {
    let use_selector = *selector != HostSelector::Named;
    let expected = if use_selector { 2 } else { 3 };
    if raw.len() != expected {
        let hint = if use_selector {
            "with --all/-t expected exactly: <LOCAL> <REMOTE>"
        } else {
            "expected exactly: <TARGETS> <LOCAL> <REMOTE> \
             (or use --all / -t/--tag with <LOCAL> <REMOTE>)"
        };
        bail!("invalid upload arguments — {hint}; got {}.", raw.len());
    }
    if use_selector {
        Ok(UploadArgs {
            targets: Vec::new(),
            local: PathBuf::from(&raw[0]),
            remote: raw[1].clone(),
        })
    } else {
        let targets = split_targets(&raw[0]);
        if targets.is_empty() {
            bail!("no target hosts given");
        }
        Ok(UploadArgs {
            targets,
            local: PathBuf::from(&raw[1]),
            remote: raw[2].clone(),
        })
    }
}

/// Reject flag combinations the transfer service cannot honour.
pub fn validate_upload_flags(options: &UploadOptions, host_count: usize) -> Result<()> {
    if options.offset > 0 && options.recursive {
        bail!("--offset cannot be combined with --recursive (-r)");
    }
    if options.offset > 0 && host_count > 1 {
        bail!("--offset can only be used when uploading to a single host");
    }
    Ok(())
}

// ─────────────────────────────────────────────────────────────────────────────
// Upload
// ─────────────────────────────────────────────────────────────────────────────

pub async fn execute_upload(command: UploadCommand, config: AppConfig) -> Result<()> {
    let style = Style::terminal();
    let UploadCommand {
        positional,
        selector,
        options,
    } = command;
    let plan = parse_upload_args(&positional, &selector)?;

    let ssh_service = SshService::new(config.clone())?;
    let targets = resolve_targets(&ssh_service, &plan, &selector, &config).await?;
    if targets.is_empty() {
        println!(
            "{} No connections matching criteria.",
            style.mark(Glyph::Dot)
        );
        return Ok(());
    }
    validate_upload_flags(&options, targets.len())?;

    let meta = tokio::fs::metadata(&plan.local)
        .await
        .map_err(|e| anyhow::anyhow!("cannot read '{}': {e}", plan.local.display()))?;
    let local_is_dir = meta.is_dir();
    if local_is_dir && !options.recursive {
        bail!(
            "'{}' is a directory — pass --recursive (-r) to upload directories",
            plan.local.display()
        );
    }
    let (size_bytes, _files) = local_stats(&plan.local).await?;

    if options.dry_run {
        let resolved = resolve_remote_path(
            &plan.remote,
            &local_basename(&plan.local),
            local_is_dir,
            false,
        );
        let host_meta = format!("{} host(s)", targets.len());
        println!(
            "{}",
            heading(&style, "Upload Dry-Run Preview", Some(&host_meta))
        );
        let mut kv = KvList::new();
        kv.push(
            "Source",
            format!(
                "{} {}",
                plan.local.display(),
                style.paint(Tone::Dim, &format!("({})", format_bytes(size_bytes)))
            ),
        );
        kv.push("Destination", style.paint(Tone::Info, &resolved));
        println!("{}", kv.render(&style));

        let mut table = Table::new(&["NAME", "TARGET"]);
        for conn in &targets {
            table.row(vec![
                style.paint(Tone::Strong, &conn.name),
                style.paint(Tone::Dim, &format!("{}@{}", conn.user, conn.host)),
            ]);
        }
        println!("\n{}", table.render(&style));
        println!(
            "\n{}",
            style.paint(Tone::Dim, "Dry-run complete. No files were transferred.")
        );
        return Ok(());
    }

    for connection in &targets {
        ssh_service.confirm_pending_change(connection)?;
    }

    println!(
        "{} Uploading {} ({}) {} {} on {} host(s)",
        style.mark(Glyph::Running),
        style.paint(Tone::Strong, &local_basename(&plan.local)),
        style.paint(Tone::Dim, &format_bytes(size_bytes)),
        style.glyph(Glyph::Arrow),
        style.paint(Tone::Info, &plan.remote),
        targets.len()
    );

    let interactive = std::io::stderr().is_terminal();
    let multi = MultiProgress::new();
    let bars: Arc<Mutex<HashMap<Uuid, ProgressBar>>> = Arc::new(Mutex::new(HashMap::new()));

    let on_event: Option<UploadEventFn> = Some(Arc::new({
        let bars = Arc::clone(&bars);
        let multi = multi.clone();
        move |event: UploadEvent| match event {
            UploadEvent::Started {
                connection_id,
                name,
                host,
            } => {
                if !interactive {
                    return;
                }
                let bar = multi.add(ProgressBar::new(0));
                let mut pb_style = ProgressStyle::with_template(
                    "{prefix:>20} {spinner} {bar:30} {bytes:>9}/{total_bytes:<9} \
                     {binary_bytes_per_sec:>11} ETA {eta:>5} {msg}",
                )
                .expect("valid indicatif template");
                if !Style::stderr().unicode {
                    pb_style = pb_style
                        .tick_strings(&["-", "\\", "|", "/", "*"])
                        .progress_chars("=>-");
                }
                bar.set_style(pb_style);
                bar.set_prefix(format!("{name} ({host})"));
                bar.enable_steady_tick(Duration::from_millis(100));
                bars.lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(connection_id, bar);
            }
            UploadEvent::Progress {
                connection_id,
                bytes_done,
                bytes_total,
            } => {
                if !interactive {
                    return;
                }
                let bars = bars.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(bar) = bars.get(&connection_id) {
                    if let Some(total) = bytes_total {
                        bar.set_length(total);
                    }
                    bar.set_position(bytes_done);
                }
            }
            UploadEvent::Finished { result } => {
                if interactive {
                    let mut bars = bars.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(bar) = bars.remove(&result.connection_id) {
                        finish_bar(&bar, &result);
                    }
                } else {
                    eprintln!("{}", host_line(&result));
                }
            }
        }
    }));

    let request = UploadRequest {
        local: plan.local,
        remote: plan.remote,
        mode: options.mode,
        offset: options.offset,
        recursive: options.recursive,
    };

    let results =
        upload_to_hosts(&config, targets, request, options.parallel.max(1), on_event).await?;

    print_summary(&style, &results);

    let failed = results.iter().filter(|r| !r.ok).count();
    if failed > 0 {
        return Err(anyhow::Error::new(SilentExit));
    }
    Ok(())
}

fn finish_bar(bar: &ProgressBar, result: &HostUploadResult) {
    let style = Style::stderr();
    let via = if result.via_scp { " (via SCP)" } else { "" };
    if result.via_scp {
        // SCP reports no byte progress: drop the empty `0 B/0 B` bar so the
        // host ends on one clean status line.
        bar.set_style(
            ProgressStyle::with_template("{prefix:>20} {msg}").expect("valid indicatif template"),
        );
    }
    if result.ok {
        bar.finish_with_message(format!(
            "{} {}{via}",
            style.mark(Glyph::Ok),
            format_bytes(result.bytes)
        ));
    } else {
        bar.abandon_with_message(format!(
            "{} {}",
            style.mark(Glyph::Bad),
            result.error.as_deref().unwrap_or("upload failed")
        ));
    }
}

fn host_line(result: &HostUploadResult) -> String {
    let style = Style::stderr();
    let via = if result.via_scp { " via SCP" } else { "" };
    if result.ok {
        format!(
            "{} {} ({}): {} in {}{via}",
            style.mark(Glyph::Ok),
            result.name,
            result.host,
            format_bytes(result.bytes),
            format_elapsed(chrono::Duration::milliseconds(result.elapsed_ms as i64)),
        )
    } else {
        format!(
            "{} {} ({}): {}",
            style.mark(Glyph::Bad),
            result.name,
            result.host,
            result.error.as_deref().unwrap_or("upload failed")
        )
    }
}

fn print_summary(style: &Style, results: &[HostUploadResult]) {
    let ok = results.iter().filter(|r| r.ok).count();
    let total = results.len();
    let meta = format!("{ok}/{total} hosts");
    println!("\n{}", heading(style, "Upload Summary", Some(&meta)));

    let mut table = Table::new(&["STATUS", "NAME", "HOST", "DETAIL"]);
    for r in results {
        if r.ok {
            let via = if r.via_scp { " (via SCP)" } else { "" };
            table.row(vec![
                format!("{} {}", style.mark(Glyph::Ok), style.paint(Tone::Ok, "ok")),
                style.paint(Tone::Strong, &r.name),
                style.paint(Tone::Dim, &r.host),
                format!(
                    "{} in {}{via}",
                    format_bytes(r.bytes),
                    format_elapsed(chrono::Duration::milliseconds(r.elapsed_ms as i64)),
                ),
            ]);
        } else {
            table.row(vec![
                format!(
                    "{} {}",
                    style.mark(Glyph::Bad),
                    style.paint(Tone::Bad, "failed")
                ),
                style.paint(Tone::Strong, &r.name),
                style.paint(Tone::Dim, &r.host),
                style.paint(Tone::Bad, r.error.as_deref().unwrap_or("upload failed")),
            ]);
        }
    }
    println!("{}", table.render(style));

    if ok == total {
        println!(
            "\n{} Uploaded to {ok}/{total} host(s).",
            style.mark(Glyph::Ok)
        );
    } else {
        println!(
            "\n{} Uploaded to {ok}/{total} host(s) ({} failed).",
            style.mark(Glyph::Bad),
            total - ok
        );
    }
}

/// Resolve the requested targets into connections, deduplicated by id.
async fn resolve_targets(
    ssh_service: &SshService,
    plan: &UploadArgs,
    selector: &HostSelector,
    config: &AppConfig,
) -> Result<Vec<Connection>> {
    let mut connections = if *selector == HostSelector::All {
        ssh_service.list_connections(None, false).await?
    } else if let HostSelector::Tag(tag) = selector {
        ssh_service.list_connections(Some(tag), false).await?
    } else if plan.targets.len() == 1 {
        // Keep the interactive fuzzy search for a single target.
        vec![resolve_connection(ssh_service, &plan.targets[0], "upload", true, config).await?]
    } else {
        let mut found = Vec::new();
        let mut missing = Vec::new();
        for name in &plan.targets {
            match ssh_service.connection(name).await? {
                Some(conn) => found.push(conn),
                None => missing.push(name.clone()),
            }
        }
        if !missing.is_empty() {
            bail!(
                "unknown connection(s): {}. Use 'bssh list' to see available names.",
                missing.join(", ")
            );
        }
        found
    };

    let mut seen = std::collections::HashSet::new();
    connections.retain(|c| seen.insert(c.id));
    Ok(connections)
}

// ─────────────────────────────────────────────────────────────────────────────
// Download

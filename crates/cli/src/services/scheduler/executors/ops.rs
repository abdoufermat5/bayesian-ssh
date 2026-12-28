//! Operational scheduled job executors (`InventorySync`, `VaultBackup`).

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

use anyhow::{Context, Result, bail};
use chrono::Utc;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{
    ExecutionOutcome, TargetMeta, elapsed_ms, failed_outcome, make_target, ok_outcome,
    summarize_targets,
};
use crate::config::{AppConfig, enforce_secure_file, ensure_secure_dir};
use crate::database::Database;
use crate::models::{RunStatus, Source, SourceKind, TargetRunStatus};
use crate::services::credentials::CREDENTIAL_PASSPHRASE_ENV;
use crate::services::crypto::encrypt_data;
use crate::services::inventory::{provider_for, secrets::SourceSecretStore, sync};

pub(super) async fn execute_inventory_sync(
    db: &Database,
    config: &AppConfig,
    run_id: Uuid,
    dry_run: bool,
    source_ids: &[Uuid],
) -> ExecutionOutcome {
    let mut targets = Vec::new();
    let sources: Vec<Source> = if source_ids.is_empty() {
        match db.list_sources() {
            Ok(list) => list
                .into_iter()
                .map(|s| s.source)
                .filter(|s| s.kind != SourceKind::Team)
                .collect(),
            Err(e) => return failed_outcome(format!("failed to list sources: {e:#}")),
        }
    } else {
        let mut out = Vec::with_capacity(source_ids.len());
        for id in source_ids {
            match db.source(&id.to_string()) {
                Ok(Some(s)) => out.push(s),
                Ok(None) => targets.push(make_target(
                    run_id,
                    &id.to_string(),
                    TargetRunStatus::Failed,
                    TargetMeta::default(),
                    "",
                    &format!("inventory source {id} not found"),
                )),
                Err(e) => return failed_outcome(format!("source lookup failed: {e:#}")),
            }
        }
        out
    };

    if sources.is_empty() && targets.is_empty() {
        return ok_outcome("no inventory sources configured".to_string(), targets);
    }

    for source in sources {
        let started = Instant::now();
        let res = sync_one_source(db, config, &source, dry_run).await;
        let ms = elapsed_ms(started);
        match res {
            Ok(msg) if dry_run => targets.push(make_target(
                run_id,
                &source.name,
                TargetRunStatus::DryRun,
                TargetMeta::timed(ms, None),
                &msg,
                "",
            )),
            Ok(msg) => targets.push(make_target(
                run_id,
                &source.name,
                TargetRunStatus::Succeeded,
                TargetMeta::timed(ms, Some(0)),
                &msg,
                "",
            )),
            Err(err) => {
                let msg = format!("{err:#}");
                if !dry_run {
                    let _ = db.record_sync_result(source.id, Utc::now(), Some(&msg));
                }
                targets.push(make_target(
                    run_id,
                    &source.name,
                    TargetRunStatus::Failed,
                    TargetMeta::timed(ms, None),
                    "",
                    &msg,
                ));
            }
        }
    }
    summarize_targets(targets, "inventory sync")
}

async fn sync_one_source(
    db: &Database,
    config: &AppConfig,
    source: &Source,
    dry_run: bool,
) -> Result<String> {
    let cloned = source.clone();
    let discovered = tokio::task::spawn_blocking(move || provider_for(cloned.kind).fetch(&cloned))
        .await
        .context("inventory fetch task panicked")??;
    let existing = db.connections_for_source(source.id)?;
    let taken = db.connection_names_not_in_source(source.id)?;
    let plan = sync::plan(&discovered, &existing, &taken, source);
    let report = if dry_run {
        plan.report(true)
    } else {
        sync::apply(db, config, source, plan, None)?
    };
    let prefix = if dry_run { "dry-run sync" } else { "synced" };
    Ok(format!(
        "{prefix}: +{} ~{} stale={} unstale={} invalid={}",
        report.added, report.updated, report.stale, report.unstaled, report.skipped_invalid
    ))
}

pub(super) struct VaultBackupOpts<'a> {
    pub output_dir: Option<&'a Path>,
    pub keep_last: u32,
    pub encrypt_export: bool,
}

pub(super) fn execute_vault_backup(
    db: &Database,
    config: &AppConfig,
    job_id: Uuid,
    run_id: Uuid,
    dry_run: bool,
    opts: VaultBackupOpts<'_>,
) -> ExecutionOutcome {
    let backup_dir = opts.output_dir.map(Path::to_path_buf).unwrap_or_else(|| {
        config
            .database_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("backups")
    });
    let keep = opts.keep_last.max(1) as usize;
    if dry_run {
        let msg = format!(
            "dry-run: would backup {} to {} (encrypt={}, keep_last={})",
            config.database_path.display(),
            backup_dir.display(),
            opts.encrypt_export,
            keep
        );
        return ok_outcome(
            msg.clone(),
            vec![make_target(
                run_id,
                "vault-backup",
                TargetRunStatus::DryRun,
                TargetMeta::default(),
                &msg,
                "",
            )],
        );
    }

    let started = Instant::now();
    let res = run_vault_backup_inner(
        db,
        config,
        job_id,
        run_id,
        &backup_dir,
        keep,
        opts.encrypt_export,
    );
    let ms = elapsed_ms(started);
    match res {
        Ok(dest) => {
            let msg = format!("backed up vault to {}", dest.display());
            ok_outcome(
                msg.clone(),
                vec![make_target(
                    run_id,
                    "vault-backup",
                    TargetRunStatus::Succeeded,
                    TargetMeta::timed(ms, Some(0)),
                    &msg,
                    "",
                )],
            )
        }
        Err(err) => {
            let msg = format!("{err:#}");
            ExecutionOutcome {
                status: RunStatus::Failed,
                summary: format!("vault backup failed: {msg}"),
                error_message: Some(msg.clone()),
                targets: vec![make_target(
                    run_id,
                    "vault-backup",
                    TargetRunStatus::Failed,
                    TargetMeta::timed(ms, None),
                    "",
                    &msg,
                )],
            }
        }
    }
}

fn run_vault_backup_inner(
    db: &Database,
    config: &AppConfig,
    job_id: Uuid,
    run_id: Uuid,
    backup_dir: &Path,
    keep: usize,
    encrypt_export: bool,
) -> Result<PathBuf> {
    let passphrase = if encrypt_export {
        Some(resolve_backup_passphrase(config, job_id)?)
    } else {
        None
    };

    ensure_secure_dir(backup_dir)?;
    let stem = format!(
        "backup-{}-{}",
        Utc::now().format("%Y%m%d-%H%M%S%.3f"),
        &run_id.to_string()[..8]
    );
    let db_path = backup_dir.join(format!("{stem}.db"));
    create_private_file(&db_path)?;

    if let Err(err) = db.vacuum_into(&db_path) {
        let _ = fs::remove_file(&db_path);
        return Err(err).context("vacuum_into backup failed");
    }
    enforce_secure_file(&db_path);

    let final_path = if let Some(pass) = passphrase {
        let enc_path = backup_dir.join(format!("{stem}.db.enc"));
        let enc_res: Result<()> = (|| {
            let plain = Zeroizing::new(fs::read(&db_path)?);
            let ct = encrypt_data(&plain, pass.as_str())?;
            let mut file = create_private_file(&enc_path)?;
            file.write_all(&ct)?;
            file.sync_all()?;
            enforce_secure_file(&enc_path);
            Ok(())
        })();
        let _ = fs::remove_file(&db_path);
        if let Err(err) = enc_res {
            let _ = fs::remove_file(&enc_path);
            return Err(err);
        }
        enc_path
    } else {
        db_path
    };

    rotate_backups(backup_dir, keep)?;
    Ok(final_path)
}

fn resolve_backup_passphrase(config: &AppConfig, job_id: Uuid) -> Result<Zeroizing<String>> {
    if let Ok(Some(pass)) = SourceSecretStore::for_config(config).get(job_id, "backup_passphrase")
        && !pass.is_empty()
    {
        return Ok(pass);
    }
    if let Ok(pass) = std::env::var(CREDENTIAL_PASSPHRASE_ENV)
        && !pass.is_empty()
    {
        return Ok(Zeroizing::new(pass));
    }
    bail!(
        "encrypt_export requires a passphrase in secret store ('backup_passphrase') or {CREDENTIAL_PASSPHRASE_ENV}"
    );
}

fn create_private_file(path: &Path) -> Result<fs::File> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
        .with_context(|| format!("create private file {}", path.display()))
}

fn rotate_backups(backup_dir: &Path, keep: usize) -> Result<()> {
    let mut files: Vec<(SystemTime, String, PathBuf)> = Vec::new();
    for entry in fs::read_dir(backup_dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_file()
            && name.starts_with("backup-")
            && (name.ends_with(".db") || name.ends_with(".db.enc"))
        {
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            files.push((mtime, name, path));
        }
    }
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    for (_, _, path) in files.into_iter().skip(keep) {
        let _ = fs::remove_file(path);
    }
    Ok(())
}

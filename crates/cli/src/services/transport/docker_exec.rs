//! Docker / Podman interactive PTY exec transport powered by `bollard`.
//!
//! URI syntax:
//! - `docker://<container>[?shell=/bin/sh&user=root]`
//! - `docker://<ssh_host>/<container>[?shell=/bin/sh&user=root]`

use crate::services::inventory::docker::connect_docker;
use anyhow::{Context, Result, anyhow, bail};
use bollard::container::LogOutput;
use bollard::exec::{CreateExecOptions, ResizeExecOptions, StartExecOptions, StartExecResults};
use futures_util::StreamExt;
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;

pub const DEFAULT_SHELL: &str = "/bin/sh";

/// Parsed `docker://` exec target URI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerExecTarget {
    pub ssh_host: Option<String>,
    pub container: String,
    pub shell: Option<String>,
    pub user: Option<String>,
    pub socket: Option<String>,
}

impl DockerExecTarget {
    /// Parse `docker://<container>` or `docker://<ssh_host>/<container>` with optional
    /// `shell`, `user`, and `socket` query parameters.
    pub fn parse(raw: &str) -> Result<Self> {
        let s = raw.trim();
        let rest = s
            .strip_prefix("docker://")
            .ok_or_else(|| anyhow!("invalid Docker exec URI '{s}': expected 'docker://' scheme"))?;
        let (path, query) = match rest.split_once('?') {
            Some((p, q)) => (p, Some(q)),
            None => (rest, None),
        };

        let parts: Vec<&str> = path
            .trim_matches('/')
            .split('/')
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .collect();

        let (ssh_host, container) = match parts.as_slice() {
            [container] => (None, (*container).to_string()),
            [host, container] => (Some((*host).to_string()), (*container).to_string()),
            _ => bail!(
                "invalid Docker exec URI '{s}': expected 'docker://<container>' or 'docker://<host>/<container>'"
            ),
        };

        let mut shell = None;
        let mut user = None;
        let mut socket = None;
        if let Some(q) = query {
            for pair in q.split('&') {
                if let Some((k, v)) = pair.split_once('=') {
                    let val = v.trim();
                    if val.is_empty() {
                        continue;
                    }
                    match k {
                        "shell" => shell = Some(val.to_string()),
                        "user" => user = Some(val.to_string()),
                        "socket" => socket = Some(val.to_string()),
                        _ => {}
                    }
                }
            }
        }

        Ok(Self {
            ssh_host,
            container,
            shell,
            user,
            socket,
        })
    }

    pub fn effective_shell(&self) -> &str {
        self.shell.as_deref().unwrap_or(DEFAULT_SHELL)
    }
}

/// Interactive channels returned by [`exec_container_pty`].
pub type DockerExecChannels = (
    mpsc::Sender<Vec<u8>>,
    mpsc::Sender<(u16, u16)>,
    mpsc::Receiver<Vec<u8>>,
);

/// Attach an interactive PTY exec session inside a Docker/Podman container via `bollard`.
///
/// Returns `(input_tx, resize_tx, output_rx)`.
pub async fn exec_container_pty(
    target: &DockerExecTarget,
    cols: u16,
    rows: u16,
) -> Result<DockerExecChannels> {
    let docker = connect_docker(target.socket.as_deref(), target.ssh_host.as_deref())?;

    let exec_config = CreateExecOptions {
        attach_stdin: Some(true),
        attach_stdout: Some(true),
        attach_stderr: Some(true),
        tty: Some(true),
        cmd: Some(vec![target.effective_shell().to_string()]),
        user: target.user.clone(),
        ..Default::default()
    };

    let created = docker
        .create_exec(&target.container, exec_config)
        .await
        .with_context(|| format!("failed to create exec in container '{}'", target.container))?;
    let exec_id = created.id;

    let start_opts = StartExecOptions {
        detach: false,
        tty: true,
        ..Default::default()
    };
    let started = docker
        .start_exec(&exec_id, Some(start_opts))
        .await
        .with_context(|| format!("failed to start exec in container '{}'", target.container))?;

    let StartExecResults::Attached {
        mut output,
        mut input,
    } = started
    else {
        bail!("container exec unexpectedly started detached");
    };

    let _ = docker
        .resize_exec(
            &exec_id,
            ResizeExecOptions {
                width: cols,
                height: rows,
            },
        )
        .await;

    let (input_tx, mut input_rx) = mpsc::channel::<Vec<u8>>(128);
    let (resize_tx, mut resize_rx) = mpsc::channel::<(u16, u16)>(32);
    let (output_tx, output_rx) = mpsc::channel::<Vec<u8>>(256);

    tokio::spawn(async move {
        while let Some(bytes) = input_rx.recv().await {
            if input.write_all(&bytes).await.is_err() {
                break;
            }
        }
    });

    tokio::spawn(async move {
        while let Some(Ok(chunk)) = output.next().await {
            let bytes = match chunk {
                LogOutput::StdOut { message }
                | LogOutput::StdErr { message }
                | LogOutput::Console { message }
                | LogOutput::StdIn { message } => message.to_vec(),
            };
            if output_tx.send(bytes).await.is_err() {
                break;
            }
        }
    });

    tokio::spawn(async move {
        while let Some((w, h)) = resize_rx.recv().await {
            if docker
                .resize_exec(
                    &exec_id,
                    ResizeExecOptions {
                        width: w,
                        height: h,
                    },
                )
                .await
                .is_err()
            {
                break;
            }
        }
    });

    Ok((input_tx, resize_tx, output_rx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_local_and_remote_docker_uris() {
        let local = DockerExecTarget::parse("docker://my-container").expect("local uri");
        assert_eq!(local.ssh_host, None);
        assert_eq!(local.container, "my-container");
        assert_eq!(local.effective_shell(), "/bin/sh");
        assert_eq!(local.user, None);

        let remote = DockerExecTarget::parse(
            "docker://prod-host/api-svc?shell=/bin/bash&user=app&socket=/run/podman.sock",
        )
        .expect("remote uri");
        assert_eq!(remote.ssh_host.as_deref(), Some("prod-host"));
        assert_eq!(remote.container, "api-svc");
        assert_eq!(remote.effective_shell(), "/bin/bash");
        assert_eq!(remote.user.as_deref(), Some("app"));
        assert_eq!(remote.socket.as_deref(), Some("/run/podman.sock"));
    }

    #[test]
    fn rejects_invalid_docker_uris() {
        assert!(DockerExecTarget::parse("k8s://default/pod").is_err());
        assert!(DockerExecTarget::parse("docker://").is_err());
        assert!(DockerExecTarget::parse("docker://a/b/c").is_err());
    }
}

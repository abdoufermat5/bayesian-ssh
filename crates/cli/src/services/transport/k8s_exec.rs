//! Kubernetes native `pods/exec` interactive PTY transport using `kube-rs`.
//!
//! URI syntax:
//! - `k8s://<context>/<namespace>/<pod>/<container>`
//! - `k8s://<namespace>/<pod>` (uses default kubeconfig context and default container)

use anyhow::{Context, Result, anyhow, bail};
use futures_util::SinkExt;
use k8s_openapi::api::core::v1::Pod;
use kube::api::{Api, AttachParams, TerminalSize};
use kube::config::KubeConfigOptions;
use kube::{Client, Config};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

/// Kubernetes WebSocket resize subprotocol channel index.
pub const RESIZE_CHANNEL: u8 = 4;

/// Parsed Kubernetes `pods/exec` target URI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct K8sExecTarget {
    pub context: Option<String>,
    pub namespace: String,
    pub pod: String,
    pub container: Option<String>,
}

impl K8sExecTarget {
    /// Parse either `k8s://<context>/<namespace>/<pod>/<container>` or shorthand `k8s://<namespace>/<pod>`.
    pub fn parse(raw: &str) -> Result<Self> {
        let s = raw.trim();
        let rest = s.strip_prefix("k8s://").ok_or_else(|| {
            anyhow!("invalid Kubernetes exec URI '{s}': expected 'k8s://' scheme")
        })?;
        let parts: Vec<&str> = rest
            .trim_matches('/')
            .split('/')
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .collect();

        match parts.as_slice() {
            [namespace, pod] => Ok(Self {
                context: None,
                namespace: (*namespace).to_string(),
                pod: (*pod).to_string(),
                container: None,
            }),
            [context, namespace, pod, container] => Ok(Self {
                context: Some((*context).to_string()),
                namespace: (*namespace).to_string(),
                pod: (*pod).to_string(),
                container: Some((*container).to_string()),
            }),
            _ => bail!(
                "invalid Kubernetes exec URI '{s}': expected 'k8s://<namespace>/<pod>' or \
                 'k8s://<context>/<namespace>/<pod>/<container>'"
            ),
        }
    }
}

/// Serialize a Kubernetes WebSocket resize frame (channel byte `4` + JSON `{"Width":cols,"Height":rows}`).
pub fn encode_resize_frame(cols: u16, rows: u16) -> Vec<u8> {
    let json = serde_json::json!({
        "Width": cols,
        "Height": rows,
    });
    let payload = json.to_string();
    let mut frame = Vec::with_capacity(1 + payload.len());
    frame.push(RESIZE_CHANNEL);
    frame.extend_from_slice(payload.as_bytes());
    frame
}

/// Interactive channels returned by [`exec_pod_pty`].
pub type ExecChannels = (
    mpsc::Sender<Vec<u8>>,
    mpsc::Sender<(u16, u16)>,
    mpsc::Receiver<Vec<u8>>,
);

/// Open an interactive PTY exec session against a Kubernetes pod using `kube`.
///
/// Returns `(input_tx, resize_tx, output_rx)`.
pub async fn exec_pod_pty(
    target: &K8sExecTarget,
    command: Vec<String>,
    cols: u16,
    rows: u16,
) -> Result<ExecChannels> {
    let client = match &target.context {
        Some(ctx) => {
            let opts = KubeConfigOptions {
                context: Some(ctx.clone()),
                ..Default::default()
            };
            let config = Config::from_kubeconfig(&opts)
                .await
                .with_context(|| format!("failed to load kubeconfig context '{ctx}'"))?;
            Client::try_from(config).context("failed to build Kubernetes client")?
        }
        None => Client::try_default()
            .await
            .context("failed to initialize default Kubernetes client")?,
    };

    let pods: Api<Pod> = Api::namespaced(client, &target.namespace);
    let mut params = AttachParams::interactive_tty();
    if let Some(ref container) = target.container {
        params = params.container(container.clone());
    }

    let exec_cmd = if command.is_empty() {
        vec!["/bin/sh".to_string()]
    } else {
        command
    };

    let mut attached = pods
        .exec(&target.pod, exec_cmd, &params)
        .await
        .with_context(|| {
            format!(
                "failed to exec into pod '{}/{}'",
                target.namespace, target.pod
            )
        })?;

    let (input_tx, mut input_rx) = mpsc::channel::<Vec<u8>>(128);
    let (resize_tx, mut resize_rx) = mpsc::channel::<(u16, u16)>(32);
    let (output_tx, output_rx) = mpsc::channel::<Vec<u8>>(256);

    if let Some(mut stdin) = attached.stdin() {
        tokio::spawn(async move {
            while let Some(bytes) = input_rx.recv().await {
                if stdin.write_all(&bytes).await.is_err() {
                    break;
                }
            }
        });
    }

    if let Some(mut stdout) = attached.stdout() {
        tokio::spawn(async move {
            let mut buf = [0u8; 4096];
            loop {
                match stdout.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if output_tx.send(buf[..n].to_vec()).await.is_err() {
                            break;
                        }
                    }
                }
            }
        });
    }

    if let Some(mut term_size) = attached.terminal_size() {
        let _ = term_size
            .send(TerminalSize {
                width: cols,
                height: rows,
            })
            .await;
        tokio::spawn(async move {
            while let Some((w, h)) = resize_rx.recv().await {
                if term_size
                    .send(TerminalSize {
                        width: w,
                        height: h,
                    })
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
    }

    Ok((input_tx, resize_tx, output_rx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_full_and_shorthand_k8s_uris() {
        let full =
            K8sExecTarget::parse("k8s://prod-ctx/default/api-pod-7f8a/app").expect("full k8s uri");
        assert_eq!(full.context.as_deref(), Some("prod-ctx"));
        assert_eq!(full.namespace, "default");
        assert_eq!(full.pod, "api-pod-7f8a");
        assert_eq!(full.container.as_deref(), Some("app"));

        let short = K8sExecTarget::parse("k8s://default/api-pod").expect("shorthand k8s uri");
        assert_eq!(short.context, None);
        assert_eq!(short.namespace, "default");
        assert_eq!(short.pod, "api-pod");
        assert_eq!(short.container, None);
    }

    #[test]
    fn rejects_invalid_k8s_uris() {
        assert!(K8sExecTarget::parse("docker://my-container").is_err());
        assert!(K8sExecTarget::parse("k8s://only-one").is_err());
        assert!(K8sExecTarget::parse("k8s://a/b/c").is_err());
        assert!(K8sExecTarget::parse("k8s://a/b/c/d/e").is_err());
    }

    #[test]
    fn serializes_resize_frame_on_channel_4() {
        let frame = encode_resize_frame(132, 43);
        assert_eq!(frame[0], RESIZE_CHANNEL);
        let parsed: serde_json::Value = serde_json::from_slice(&frame[1..]).expect("resize json");
        assert_eq!(parsed["Width"], 132);
        assert_eq!(parsed["Height"], 43);
    }
}

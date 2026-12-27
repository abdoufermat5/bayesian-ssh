//! Fleet post-quantum KEX readiness scanner.
//!
//! Opens a TCP connection, exchanges SSH banners, reads the server's
//! `SSH_MSG_KEXINIT` packet per RFC 4253, and classifies the best advertised
//! key-exchange algorithm without performing authentication.

use super::ssh_kex::{KexClassification, classify_kex, parse_kexinit_algorithms};
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

const CLIENT_BANNER: &[u8] = b"SSH-2.0-bssh_pqc_audit\r\n";
const MAX_PRE_BANNER_LINES: usize = 32;
const MAX_BANNER_LINE_BYTES: usize = 4096;
/// RFC 4253 §6.1 recommends supporting packets up to 35,000 bytes.
const MAX_SSH_PACKET_LEN: usize = 35_000;

/// Result of probing a single host's advertised SSH KEX algorithms.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PqcProbeResult {
    pub host: String,
    pub port: u16,
    pub reachable: bool,
    pub banner: Option<String>,
    pub offered_kex: Vec<String>,
    pub best_kex: KexClassification,
    pub error: Option<String>,
}

/// Aggregated fleet readiness report produced by [`summarize_fleet`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FleetPqcReport {
    pub total_hosts: usize,
    pub pq_count: usize,
    pub classical_count: usize,
    pub unreachable_count: usize,
    /// Percentage of total hosts advertising hybrid PQ KEX (`0.0..=100.0`).
    pub readiness_percent: f32,
    /// Reachable hosts that do not advertise any recognized PQ KEX algorithm.
    pub remediation_queue: Vec<String>,
    pub results: Vec<PqcProbeResult>,
}

/// Choose the highest-tier KEX classification from an advertised algorithm list.
pub fn select_best_kex(offered: &[String]) -> KexClassification {
    let mut first_classical: Option<KexClassification> = None;
    for alg in offered {
        let cls = classify_kex(alg);
        if cls.is_post_quantum() {
            return cls;
        }
        if first_classical.is_none() && matches!(cls, KexClassification::Classical { .. }) {
            first_classical = Some(cls);
        }
    }
    first_classical.unwrap_or(KexClassification::Unknown)
}

async fn read_server_banner<R: tokio::io::AsyncBufRead + Unpin>(reader: &mut R) -> Result<String> {
    for _ in 0..MAX_PRE_BANNER_LINES {
        let mut line = Vec::with_capacity(64);
        let mut total = 0usize;
        loop {
            let chunk = reader.fill_buf().await?;
            if chunk.is_empty() {
                bail!("remote closed connection before sending SSH banner");
            }
            if let Some(pos) = chunk.iter().position(|&b| b == b'\n') {
                let take = pos + 1;
                total = total
                    .checked_add(take)
                    .ok_or_else(|| anyhow::anyhow!("banner length overflow"))?;
                ensure!(
                    total <= MAX_BANNER_LINE_BYTES,
                    "SSH banner line exceeds {MAX_BANNER_LINE_BYTES} bytes"
                );
                line.extend_from_slice(&chunk[..take]);
                reader.consume(take);
                break;
            }
            let take = chunk.len();
            total = total
                .checked_add(take)
                .ok_or_else(|| anyhow::anyhow!("banner length overflow"))?;
            ensure!(
                total <= MAX_BANNER_LINE_BYTES,
                "SSH banner line exceeds {MAX_BANNER_LINE_BYTES} bytes"
            );
            line.extend_from_slice(chunk);
            reader.consume(take);
        }

        let text = String::from_utf8_lossy(&line)
            .trim_end_matches(['\r', '\n'])
            .to_string();
        if text.starts_with("SSH-") {
            return Ok(text);
        }
    }
    bail!("did not receive SSH banner within {MAX_PRE_BANNER_LINES} lines")
}

async fn read_ssh_packet_payload<R: AsyncReadExt + Unpin>(reader: &mut R) -> Result<Vec<u8>> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf).await?;
    let packet_len = u32::from_be_bytes(len_buf) as usize;
    ensure!(
        (2..=MAX_SSH_PACKET_LEN).contains(&packet_len),
        "invalid SSH packet length: {packet_len}"
    );

    let mut body = vec![0u8; packet_len];
    reader.read_exact(&mut body).await?;
    let padding_len = body[0] as usize;
    ensure!(
        padding_len < packet_len,
        "invalid SSH packet padding length: {padding_len} for packet_len {packet_len}"
    );
    let payload_end = packet_len - padding_len;
    Ok(body[1..payload_end].to_vec())
}

async fn probe_host_inner(host: &str, port: u16) -> Result<(String, Vec<String>)> {
    let stream = TcpStream::connect((host, port)).await?;
    let mut buffered = BufReader::new(stream);
    let banner = read_server_banner(&mut buffered).await?;
    buffered.get_mut().write_all(CLIENT_BANNER).await?;
    buffered.get_mut().flush().await?;
    let payload = read_ssh_packet_payload(&mut buffered).await?;
    let offered = parse_kexinit_algorithms(&payload)?;
    Ok((banner, offered))
}

/// Probe `host:port` for its advertised SSH KEX algorithms within `timeout`.
pub async fn probe_host_kex(host: &str, port: u16, timeout: Duration) -> PqcProbeResult {
    match tokio::time::timeout(timeout, probe_host_inner(host, port)).await {
        Ok(Ok((banner, offered_kex))) => {
            let best_kex = select_best_kex(&offered_kex);
            PqcProbeResult {
                host: host.to_string(),
                port,
                reachable: true,
                banner: Some(banner),
                offered_kex,
                best_kex,
                error: None,
            }
        }
        Ok(Err(err)) => PqcProbeResult {
            host: host.to_string(),
            port,
            reachable: false,
            banner: None,
            offered_kex: Vec::new(),
            best_kex: KexClassification::Unknown,
            error: Some(err.to_string()),
        },
        Err(_) => PqcProbeResult {
            host: host.to_string(),
            port,
            reachable: false,
            banner: None,
            offered_kex: Vec::new(),
            best_kex: KexClassification::Unknown,
            error: Some(format!("probe timed out after {}ms", timeout.as_millis())),
        },
    }
}

/// Summarize individual host probe results into a [`FleetPqcReport`].
///
/// `readiness_percent` is computed as `(pq_count / total_hosts) * 100.0`
/// (or `0.0` when `results` is empty). Reachable non-PQ hosts are listed in
/// `remediation_queue` as `host:port`.
pub fn summarize_fleet(results: &[PqcProbeResult]) -> FleetPqcReport {
    let mut pq_count = 0usize;
    let mut classical_count = 0usize;
    let mut unreachable_count = 0usize;
    let mut remediation_queue = Vec::new();

    for r in results {
        if !r.reachable {
            unreachable_count += 1;
        } else if r.best_kex.is_post_quantum() {
            pq_count += 1;
        } else {
            classical_count += 1;
            remediation_queue.push(format!("{}:{}", r.host, r.port));
        }
    }

    let total_hosts = results.len();
    let readiness_percent = if total_hosts == 0 {
        0.0
    } else {
        (pq_count as f32 / total_hosts as f32) * 100.0
    };

    FleetPqcReport {
        total_hosts,
        pq_count,
        classical_count,
        unreachable_count,
        readiness_percent,
        remediation_queue,
        results: results.to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(host: &str, reachable: bool, best: KexClassification) -> PqcProbeResult {
        PqcProbeResult {
            host: host.to_string(),
            port: 22,
            reachable,
            banner: reachable.then(|| "SSH-2.0-OpenSSH_9.9".to_string()),
            offered_kex: Vec::new(),
            best_kex: best,
            error: (!reachable).then(|| "connection refused".to_string()),
        }
    }

    #[test]
    fn select_best_kex_prefers_post_quantum() {
        let offered = vec![
            "curve25519-sha256".to_string(),
            "mlkem768x25519-sha256".to_string(),
        ];
        assert!(select_best_kex(&offered).is_post_quantum());

        let classical_only = vec!["diffie-hellman-group14-sha256".to_string()];
        assert_eq!(
            select_best_kex(&classical_only),
            KexClassification::Classical {
                algorithm: "diffie-hellman-group14-sha256".to_string()
            }
        );

        assert_eq!(select_best_kex(&[]), KexClassification::Unknown);
    }

    #[test]
    fn summarize_fleet_counts_and_remediation_queue() {
        let empty = summarize_fleet(&[]);
        assert_eq!(empty.total_hosts, 0);
        assert_eq!(empty.readiness_percent, 0.0);
        assert!(empty.remediation_queue.is_empty());

        let results = vec![
            probe(
                "pq1.example",
                true,
                KexClassification::PostQuantum {
                    algorithm: "mlkem768x25519-sha256".to_string(),
                },
            ),
            probe(
                "pq2.example",
                true,
                KexClassification::PostQuantum {
                    algorithm: "sntrup761x25519-sha512@openssh.com".to_string(),
                },
            ),
            probe(
                "old.example",
                true,
                KexClassification::Classical {
                    algorithm: "curve25519-sha256".to_string(),
                },
            ),
            probe("down.example", false, KexClassification::Unknown),
        ];

        let report = summarize_fleet(&results);
        assert_eq!(report.total_hosts, 4);
        assert_eq!(report.pq_count, 2);
        assert_eq!(report.classical_count, 1);
        assert_eq!(report.unreachable_count, 1);
        assert!((report.readiness_percent - 50.0).abs() < f32::EPSILON);
        assert_eq!(report.remediation_queue, vec!["old.example:22"]);
    }
}

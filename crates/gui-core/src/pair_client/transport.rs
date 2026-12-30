//! Blind relay HTTP room lifecycle and encrypted WebSocket transport loop.

use std::collections::HashMap;
use std::time::Duration as StdDuration;

use anyhow::{Context, Result, anyhow, bail};
use bayesian_ssh::services::pqc::envelope::{HybridRecipientKeypair, HybridRecipientPublicKey};
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use rand::RngCore;
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::crypto::{
    PairWireMessage, new_wire_cipher, open_wire_message_with_cipher, seal_wire_message_with_cipher,
    unwrap_room_key_from_b64, wrap_room_key_for_peer,
};
use super::{PairClientConfig, PairClientHandle, PairConnectionStatus};
use crate::events::CoreEvent;

const DEFAULT_ROOM_TTL_SECS: u64 = 3600;
const HTTP_TIMEOUT: StdDuration = StdDuration::from_secs(15);
const PAIR_OUTBOUND_CHANNEL_CAP: usize = 256;

#[derive(Debug, Serialize)]
struct CreateRoomRequest {
    ttl_secs: u64,
    wrapped_keys: HashMap<Uuid, String>,
}

#[derive(Debug, Deserialize)]
struct CreateRoomResponse {
    room_id: Uuid,
}

#[derive(Debug, Deserialize)]
struct GetRoomResponse {
    #[serde(default)]
    wrapped_key_b64: Option<String>,
    #[serde(default)]
    wrapped_keys: HashMap<Uuid, String>,
}

pub(super) struct HostCleanup {
    pub(super) http_base: String,
    pub(super) team_id: Uuid,
    pub(super) room_id: Uuid,
    pub(super) bearer_token: String,
}

pub(crate) struct ActiveTransport {
    pub(super) tx: mpsc::Sender<PairWireMessage>,
    pub(super) shutdown: Option<oneshot::Sender<()>>,
    pub(super) cleanup: Option<HostCleanup>,
}

struct WsSessionParams {
    generation: u64,
    cfg: PairClientConfig,
    ws_base: String,
    room_id: Uuid,
    is_host: bool,
    room_key: Zeroizing<[u8; 32]>,
    cleanup: Option<HostCleanup>,
}

pub(super) fn normalize_relay_bases(relay_url: &str) -> (String, String) {
    let trimmed = relay_url.trim().trim_end_matches('/');
    if let Some(rest) = trimmed.strip_prefix("wss://") {
        (format!("https://{rest}"), format!("wss://{rest}"))
    } else if let Some(rest) = trimmed.strip_prefix("ws://") {
        (format!("http://{rest}"), format!("ws://{rest}"))
    } else if let Some(rest) = trimmed.strip_prefix("https://") {
        (format!("https://{rest}"), format!("wss://{rest}"))
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        (format!("http://{rest}"), format!("ws://{rest}"))
    } else {
        (format!("https://{trimmed}"), format!("wss://{trimmed}"))
    }
}

fn build_http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(HTTP_TIMEOUT)
        .build()
        .context("failed to build Pair Ops HTTP client")
}

pub(super) async fn delete_room_http(
    http_base: &str,
    team_id: Uuid,
    room_id: Uuid,
    bearer_token: &str,
) -> Result<()> {
    let client = build_http_client()?;
    let url = format!("{http_base}/v1/teams/{team_id}/pair/rooms/{room_id}");
    let _ = client.delete(&url).bearer_auth(bearer_token).send().await?;
    Ok(())
}

pub(super) async fn run_host_flow(
    handle: PairClientHandle,
    generation: u64,
    cfg: PairClientConfig,
    peer_pubkeys: Vec<(Uuid, HybridRecipientPublicKey)>,
) -> Result<()> {
    let (http_base, ws_base) = normalize_relay_bases(&cfg.relay_url);
    let mut raw_key = [0u8; 32];
    OsRng.fill_bytes(&mut raw_key);
    let room_key = Zeroizing::new(raw_key);

    let mut wrapped_keys = HashMap::with_capacity(peer_pubkeys.len());
    for (peer_id, pubkey) in &peer_pubkeys {
        wrapped_keys.insert(*peer_id, wrap_room_key_for_peer(&room_key, pubkey)?);
    }

    let client = build_http_client()?;
    let url = format!("{http_base}/v1/teams/{}/pair/rooms", cfg.team_id);
    let resp = client
        .post(&url)
        .bearer_auth(&cfg.bearer_token)
        .json(&CreateRoomRequest {
            ttl_secs: DEFAULT_ROOM_TTL_SECS,
            wrapped_keys,
        })
        .send()
        .await
        .context("POST pair room failed")?;
    if !resp.status().is_success() {
        bail!("relay rejected room creation: HTTP {}", resp.status());
    }
    let created: CreateRoomResponse = resp
        .json()
        .await
        .context("invalid create room JSON response")?;

    let cleanup = Some(HostCleanup {
        http_base,
        team_id: cfg.team_id,
        room_id: created.room_id,
        bearer_token: cfg.bearer_token.clone(),
    });
    run_ws_loop(
        handle,
        WsSessionParams {
            generation,
            cfg,
            ws_base,
            room_id: created.room_id,
            is_host: true,
            room_key,
            cleanup,
        },
    )
    .await
}

pub(super) async fn run_join_flow(
    handle: PairClientHandle,
    generation: u64,
    cfg: PairClientConfig,
    room_id: Uuid,
    local_keypair: HybridRecipientKeypair,
) -> Result<()> {
    let (http_base, ws_base) = normalize_relay_bases(&cfg.relay_url);
    let client = build_http_client()?;
    let url = format!("{http_base}/v1/teams/{}/pair/rooms/{room_id}", cfg.team_id);
    let resp = client
        .get(&url)
        .bearer_auth(&cfg.bearer_token)
        .send()
        .await
        .context("GET pair room failed")?;
    if !resp.status().is_success() {
        bail!("relay rejected room lookup: HTTP {}", resp.status());
    }
    let room: GetRoomResponse = resp
        .json()
        .await
        .context("invalid get room JSON response")?;
    let wrapped_b64 = room
        .wrapped_key_b64
        .or_else(|| room.wrapped_keys.get(&cfg.device_id).cloned())
        .ok_or_else(|| anyhow!("no wrapped room key found for device {}", cfg.device_id))?;
    let room_key = unwrap_room_key_from_b64(&wrapped_b64, &local_keypair)?;

    run_ws_loop(
        handle,
        WsSessionParams {
            generation,
            cfg,
            ws_base,
            room_id,
            is_host: false,
            room_key,
            cleanup: None,
        },
    )
    .await
}

async fn run_ws_loop(handle: PairClientHandle, params: WsSessionParams) -> Result<()> {
    let ws_url = format!(
        "{}/v1/teams/{}/pair/rooms/{}/ws",
        params.ws_base, params.cfg.team_id, params.room_id
    );
    let mut req = ws_url
        .into_client_request()
        .context("failed to build Pair Ops WebSocket request")?;
    let auth_val = HeaderValue::from_str(&format!("Bearer {}", params.cfg.bearer_token))
        .context("invalid bearer token header")?;
    req.headers_mut().insert("Authorization", auth_val);

    let cipher = new_wire_cipher(&params.room_key)?;
    let (ws_stream, _) = connect_async(req)
        .await
        .context("failed to connect to Pair Ops relay WebSocket")?;
    let (mut ws_sink, mut ws_source) = ws_stream.split();
    let (tx, mut rx) = mpsc::channel::<PairWireMessage>(PAIR_OUTBOUND_CHANNEL_CAP);
    let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();

    let _ = tx.try_send(PairWireMessage::PeerJoined {
        device_id: params.cfg.device_id,
        display_name: params.cfg.display_name.clone(),
        verified_pqc: true,
    });

    let room_str = params.room_id.to_string();
    let bus = {
        let mut guard = handle.inner.lock().unwrap_or_else(|p| p.into_inner());
        if guard.generation != params.generation {
            return Ok(());
        }
        guard.room_id = Some(room_str.clone());
        guard.status = PairConnectionStatus::Connected {
            room_id: room_str.clone(),
            is_host: params.is_host,
        };
        guard.transport = Some(ActiveTransport {
            tx,
            shutdown: Some(shutdown_tx),
            cleanup: params.cleanup,
        });
        guard.append_audit(format!(
            "Connected to E2E room {room_str} ({})",
            if params.is_host { "host" } else { "peer" }
        ));
        guard.bump_revision();
        guard.bus.clone()
    };
    bus.emit(CoreEvent::PairOpsUpdated);

    loop {
        tokio::select! {
            _ = &mut shutdown_rx => {
                let _ = ws_sink.send(Message::Close(None)).await;
                break;
            }
            outbound = rx.recv() => {
                let Some(msg) = outbound else { break; };
                if let Ok(frame) = seal_wire_message_with_cipher(&cipher, &msg)
                    && ws_sink.send(Message::Binary(frame.into())).await.is_err()
                {
                    break;
                }
            }
            inbound = ws_source.next() => {
                match inbound {
                    Some(Ok(Message::Binary(bin))) => {
                        if let Ok(msg) = open_wire_message_with_cipher(&cipher, bin.as_ref()) {
                            let state_changed = {
                                let mut guard = handle.inner.lock().unwrap_or_else(|p| p.into_inner());
                                if guard.generation == params.generation {
                                    guard.handle_wire_message_status(msg, Utc::now()).1
                                } else {
                                    false
                                }
                            };
                            if state_changed {
                                bus.emit(CoreEvent::PairOpsUpdated);
                            }
                        }
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        let _ = ws_sink.send(Message::Pong(payload)).await;
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(err)) => return Err(err.into()),
                    _ => {}
                }
            }
        }
    }

    let mut guard = handle.inner.lock().unwrap_or_else(|p| p.into_inner());
    if guard.generation == params.generation {
        guard.transport = None;
        guard.room_id = None;
        guard.status = PairConnectionStatus::Disconnected;
        guard.bump_revision();
    }
    drop(guard);
    bus.emit(CoreEvent::PairOpsUpdated);
    Ok(())
}

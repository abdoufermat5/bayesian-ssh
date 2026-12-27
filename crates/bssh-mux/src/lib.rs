//! Resilient remote session multiplexer for Bayesian SSH v3.
//!
//! Provides a Unix-socket PTY daemon with HMAC-SHA256 authentication, a bounded
//! scrollback ring with OSC 7/133 tracking, an async client, and a zero-install
//! `tmux`/`screen` fallback adapter.

pub mod client;
pub mod protocol;
pub mod ring;
pub mod server;
pub mod tmux_fallback;

pub use client::{AttachedSession, MuxClient, MuxEvent};
pub use protocol::{
    MAX_FRAME_LEN, MuxClientMsg, MuxServerMsg, MuxSessionInfo, PROTOCOL_VERSION, ProtocolError,
    ReplayChunk,
};
pub use ring::{DEFAULT_RING_CAPACITY_BYTES, Osc133Marker, ScrollbackRing};
pub use server::{MuxServer, default_runtime_dir, default_socket_path, token_path_for_socket};
pub use tmux_fallback::{
    RemoteMuxCapability, build_attach_or_create_command, detect_mux_probe_command,
    format_session_name, parse_mux_probe_output, sanitize_session_slug,
};

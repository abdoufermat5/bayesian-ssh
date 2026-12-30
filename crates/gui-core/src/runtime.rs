//! Process-wide shared multi-threaded Tokio runtime for `bssh-gui-core`.
//!
//! Consolidates background async tasks (SFTP, SSH tunnels, external transports,
//! Pair Ops WebSocket relay, Trust probes, and AI control/LLM I/O) onto a single
//! lazily initialized runtime instead of spawning redundant runtimes per subsystem.

use std::sync::OnceLock;

use tokio::runtime::Runtime;

/// Returns the shared multi-threaded Tokio runtime for `bssh-gui-core`.
pub(crate) fn shared_runtime() -> &'static Runtime {
    static RT: OnceLock<Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .thread_name("bssh-gui-async")
            .build()
            .expect("failed to initialize shared bssh-gui-core tokio runtime")
    })
}

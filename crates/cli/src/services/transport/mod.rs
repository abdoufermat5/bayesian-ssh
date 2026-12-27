//! SSH transport abstraction.
//!
//! The `SshTransport` trait lets callers (CLI, GUI, transfer service) stay
//! transport-agnostic. Concrete impls live in sibling modules.

pub mod cli_console;
pub mod cloud;
pub mod dispatcher;
pub mod docker_exec;
pub mod k8s_exec;
pub mod proxmox_termproxy;
pub mod russh_impl;
pub mod scp_impl;
pub mod sftp_impl;
pub mod socks5;
pub mod ssm_ws;
pub mod subprocess_impl;
pub mod types;
pub mod vmware_console;

pub use dispatcher::{TransportKind, execute_with_fallback, pick_kind};
pub use russh_impl::RusshTransport;
pub use sftp_impl::RusshSftpSession;
pub use subprocess_impl::SubprocessTransport;
pub use types::*;

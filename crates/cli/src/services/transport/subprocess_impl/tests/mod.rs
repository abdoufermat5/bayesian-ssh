//! Subprocess transport — shells out to `ssh`/`scp`/`sftp`.
//!
//! This is the existing behavior extracted behind the `SshTransport` trait.

mod credentials;
mod stderr;

mod argv;
mod forward;
mod process;

use crate::models::Connection;

pub(super) fn c(kerb: bool, bastion: Option<&str>, key: Option<&str>) -> Connection {
    Connection {
        bastion: bastion.map(String::from),
        use_kerberos: kerb,
        key_path: key.map(String::from),
        ..Connection::new("x".into(), "target.example".into(), "alice".into(), 2222)
    }
}

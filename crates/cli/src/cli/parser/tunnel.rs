//! `bssh tunnel` subcommands.

use clap::{ArgGroup, Subcommand};

#[derive(Subcommand)]
pub enum TunnelCommands {
    /// Save a named SSH port-forwarding profile (-L, -R, or -D)
    #[command(
        long_about = "Save a reusable SSH tunnel profile linked to a saved connection.\n\n\
            Specify exactly one forwarding mode:\n\
              -L [bind_addr:]bind_port:remote_host:remote_port   Local port forward\n\
              -R [remote_bind:]remote_port:local_host:local_port Remote port forward\n\
              -D [bind_addr:]bind_port                           Dynamic SOCKS5 proxy\n\n\
            Examples:\n\
              bssh tunnel add pg db-prod -L 5432:localhost:5432 --description 'Prod Postgres'\n\
              bssh tunnel add dev-hook app01 -R 8080:127.0.0.1:3000\n\
              bssh tunnel add socks bastion -D 1080 --auto-reconnect",
        group(
            ArgGroup::new("forward_spec")
                .required(true)
                .multiple(false)
                .args(["local", "remote", "dynamic"])
        )
    )]
    Add {
        /// Unique name for this saved tunnel
        name: String,
        /// Target connection name, alias, or hostname
        host: String,
        /// Local forward spec: [bind_addr:]bind_port:remote_host:remote_port
        #[arg(short = 'L', value_name = "SPEC")]
        local: Option<String>,
        /// Remote forward spec: [remote_bind:]remote_port:local_host:local_port
        #[arg(short = 'R', value_name = "SPEC")]
        remote: Option<String>,
        /// Dynamic SOCKS5 spec: [bind_addr:]bind_port
        #[arg(short = 'D', value_name = "SPEC")]
        dynamic: Option<String>,
        /// Automatically reconnect if the tunnel drops
        #[arg(long)]
        auto_reconnect: bool,
        /// Optional human-readable description for this tunnel
        #[arg(long, value_name = "TEXT")]
        description: Option<String>,
    },

    /// List saved tunnel profiles
    #[command(
        long_about = "List saved SSH tunnel profiles in the active environment.\n\n\
            Examples:\n\
              bssh tunnel list\n\
              bssh tunnel list --host db-prod\n\
              bssh tunnel list --json"
    )]
    List {
        /// Show only tunnels for this connection
        #[arg(long, value_name = "HOST")]
        host: Option<String>,
        /// Output tunnel profiles as JSON
        #[arg(long)]
        json: bool,
    },

    /// Bring up one or more saved tunnels in the foreground until Ctrl+C
    #[command(
        long_about = "Start one or more saved tunnels concurrently in the foreground.\n\n\
            Pass tunnel names, or pass --host <HOST> to bring up all tunnels saved for that host.\n\
            Press Ctrl+C to cleanly tear down every active tunnel.\n\n\
            Examples:\n\
              bssh tunnel up pg\n\
              bssh tunnel up pg redis socks\n\
              bssh tunnel up --host db-prod"
    )]
    Up {
        /// Saved tunnel name(s) to start (optional when --host is given)
        #[arg(value_name = "NAME", required_unless_present = "host")]
        names: Vec<String>,
        /// Start all saved tunnels for this host, or verify named tunnels belong to it
        #[arg(long, value_name = "HOST")]
        host: Option<String>,
    },

    /// Remove a saved tunnel profile
    Remove {
        /// Name or ID of the tunnel to remove
        name: String,
    },
}

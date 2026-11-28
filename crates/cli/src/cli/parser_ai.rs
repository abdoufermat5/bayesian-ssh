//! `bssh ai ...` arguments, one `AiArgs*` struct per command.

use clap::{Args, Subcommand};

#[derive(Subcommand, Debug)]
pub enum AiCommands {
    /// Run the MCP server for an agent (stdio). Point your agent's MCP config here.
    Mcp(AiArgsMcp),
    /// Show how a command is parsed, tagged and decided
    Explain(AiArgsExplain),
    /// List, show, set or test agent policies
    Policy(AiArgsPolicy),
    /// Approve or deny a pending agent request
    Approve(AiArgsApprove),
    /// Stop a running agent session
    Stop(AiArgsStop),
    /// Resume a run paused by the circuit breaker
    Resume(AiArgsResume),
    /// Show running agent sessions, pending approvals and grants
    Status(AiArgsStatus),
    /// Show what agents did: calls, decisions, approvals, changes
    Log(AiArgsLog),
    /// Replay the recorded output of an agent run
    Replay(AiArgsReplay),
    /// Configure an agent client (claude-code, codex, cursor, vscode, claude-desktop, omp, antigravity/agy) to use bssh
    Install(AiArgsInstall),
    /// Prepare hosts for agents: create the low-privilege bssh-agent user (needs root once)
    Setup(AiArgsSetup),
    /// Check each host's enforcement: jail, certificates, agent user, client config
    Doctor(AiArgsDoctor),
    /// Local certificate authority for approval-bound certificates
    Ca(AiArgsCa),
    /// Serve MCP over HTTP for unattended agents (gateway)
    Serve(AiArgsServe),
    /// Issue a short-lived gateway token for an agent identity
    Token(AiArgsToken),
    /// Follow what agents do, live, and answer approval requests
    Watch(AiArgsWatch),
    /// Delete or archive old runs: log entries, recordings, change backups, run records
    Prune(AiArgsPrune),
}

#[derive(Args, Debug)]
pub struct AiArgsMcp {
    /// Policy name from `ai.policies` in config.json
    #[arg(long, default_value = "default")]
    pub policy: String,
}

#[derive(Args, Debug)]
pub struct AiArgsExplain {
    /// Policy to decide with
    #[arg(long, default_value = "default")]
    pub policy: String,
    /// Host to decide for (its tags and enforcement matter)
    #[arg(long)]
    pub host: Option<String>,
    #[arg(long)]
    pub json: bool,
    /// The command, quoted or after --
    #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
    pub command: Vec<String>,
}

#[derive(Args, Debug)]
pub struct AiArgsPolicy {
    #[command(subcommand)]
    pub command: AiPolicyCommands,
}

#[derive(Subcommand, Debug)]
pub enum AiPolicyCommands {
    /// List policies
    List,
    /// Print a policy as JSON (built-in profile defaults applied)
    Show {
        #[arg(default_value = "default")]
        name: String,
    },
    /// Write a policy into this environment's config.json
    Set {
        /// Policy name, e.g. `default`
        name: String,
        /// observe, operate or oncall (kept from the existing policy when omitted)
        #[arg(long)]
        profile: Option<String>,
        /// Hosts carrying this tag are in scope (repeatable); replaces the stored tags
        #[arg(long = "tag", value_name = "TAG")]
        tag: Vec<String>,
        /// Connection name in scope, globs allowed (repeatable); replaces the stored hosts
        #[arg(long = "host", value_name = "HOST")]
        host: Vec<String>,
        /// Every host: scope.tags becomes ["*"]
        #[arg(long)]
        all_hosts: bool,
    },
    /// Run every command in FILE (one per line, `# expect: allow|ask|deny` optional) against a policy
    Test {
        file: String,
        #[arg(long, default_value = "default")]
        policy: String,
        #[arg(long)]
        host: Option<String>,
    },
}

#[derive(Args, Debug)]
pub struct AiArgsApprove {
    /// Request id (omit to pick from the pending list)
    pub request_id: Option<String>,
    /// Deny instead of approving
    #[arg(long)]
    pub deny: bool,
    #[arg(long)]
    pub reason: Option<String>,
    /// Only list pending requests
    #[arg(long)]
    pub list: bool,
    /// Also grant the same kind of call for this many minutes
    #[arg(long, value_name = "MINUTES")]
    pub grant: Option<u32>,
    /// Keep answering requests as they arrive until Ctrl-C
    #[arg(long)]
    pub follow: bool,
}

#[derive(Args, Debug)]
pub struct AiArgsStop {
    /// Run id (omit with --all, or when only one run is active)
    pub run: Option<String>,
    #[arg(long)]
    pub all: bool,
}

#[derive(Args, Debug)]
pub struct AiArgsResume {
    /// Run id (omit when only one run is active)
    pub run: Option<String>,
}

#[derive(Args, Debug)]
pub struct AiArgsStatus {
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct AiArgsLog {
    /// Run id (omit for the list of recent runs)
    pub run: Option<String>,
    #[arg(long, default_value_t = 20)]
    pub limit: usize,
    #[arg(long)]
    pub json: bool,
    /// Print the run report (changes, diffs, undo points) instead of the event list
    #[arg(long)]
    pub report: bool,
    /// The full report as a document to read or share: txt, md, html, pdf or json
    #[arg(long, value_name = "FORMAT")]
    pub format: Option<crate::services::ai::report_doc::ReportFormat>,
    /// Write the report document to this file (needed for pdf; the format defaults to its extension)
    #[arg(long, short = 'o', value_name = "FILE")]
    pub output: Option<std::path::PathBuf>,
}

#[derive(Args, Debug)]
pub struct AiArgsReplay {
    pub run: String,
    /// Only this call
    #[arg(long)]
    pub call: Option<String>,
}

#[derive(Args, Debug)]
pub struct AiArgsInstall {
    /// claude-code, codex, cursor, vscode, claude-desktop, omp or antigravity (agy)
    pub client: String,
    #[arg(long, default_value = "default")]
    pub policy: String,
    /// Also install a hook that steers raw ssh/scp to bssh tools
    #[arg(long)]
    pub guard: bool,
    /// Print what would change
    #[arg(long)]
    pub dry_run: bool,
    /// Remove bssh from the client's config
    #[arg(long)]
    pub uninstall: bool,
}

#[derive(Args, Debug)]
pub struct AiArgsSetup {
    /// Connection name (or use --tag)
    pub target: Option<String>,
    #[arg(short = 't', long)]
    pub tag: Option<String>,
    #[arg(long)]
    pub dry_run: bool,
    /// Don't ask for confirmation
    #[arg(short = 'y', long)]
    pub yes: bool,
}

#[derive(Args, Debug)]
pub struct AiArgsDoctor {
    pub target: Option<String>,
    #[arg(short = 't', long)]
    pub tag: Option<String>,
    /// Policy whose write paths drive the sudoers suggestions
    #[arg(long, default_value = "default")]
    pub policy: String,
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct AiArgsCa {
    #[command(subcommand)]
    pub command: AiCaCommands,
}

#[derive(Subcommand, Debug)]
pub enum AiCaCommands {
    /// Create the local CA key (sealed like the local vault)
    Init,
    /// Print the CA public key
    Show,
    /// Make hosts trust the CA for the bssh-agent principal (needs root once)
    Trust {
        target: Option<String>,
        #[arg(short = 't', long)]
        tag: Option<String>,
        #[arg(long)]
        dry_run: bool,
        #[arg(short = 'y', long)]
        yes: bool,
    },
}

#[derive(Args, Debug)]
pub struct AiArgsServe {
    /// Address to listen on (plain HTTP: keep it on localhost, put a TLS reverse proxy in front)
    #[arg(long, default_value = "127.0.0.1:8765")]
    pub listen: String,
    /// Policy name; Teams agents always run the admin-signed policy of their credential
    #[arg(long, default_value = "default")]
    pub policy: String,
    /// Agent identity to run, `<team>/<agent>` (see `bssh teams agent add`)
    #[arg(long, value_name = "TEAM/AGENT")]
    pub agent: String,
    /// Allow a non-loopback --listen address
    #[arg(long)]
    pub allow_remote: bool,
}

#[derive(Args, Debug)]
pub struct AiArgsToken {
    /// Agent identity (team/name)
    pub agent: String,
    #[arg(long, default_value = "1h")]
    pub ttl: String,
}

#[derive(Args, Debug)]
pub struct AiArgsWatch {
    /// Only this run (id or unique prefix)
    #[arg(long)]
    pub run: Option<String>,
    /// Only calls on this host
    #[arg(long)]
    pub host: Option<String>,
    /// One event per line as JSON; no prompts, no raw mode
    #[arg(long)]
    pub json: bool,
}

#[derive(Args, Debug)]
pub struct AiArgsPrune {
    /// Runs that ended more than this long ago: 30d, 12h or 2w (days, rounded up)
    #[arg(long, value_name = "AGE")]
    pub older_than: Option<String>,
    /// This run, id or unique prefix (repeatable)
    #[arg(long = "run", value_name = "ID")]
    pub run: Vec<String>,
    /// Every run that has ended
    #[arg(long)]
    pub all: bool,
    /// Copy everything to DIR before removing it (default: <ai dir>/archive/<timestamp>)
    #[arg(long, value_name = "DIR", num_args = 0..=1)]
    pub archive: Option<Option<std::path::PathBuf>>,
    /// Reset the audit chain and remove every AI artifact (needs --all and no active run)
    #[arg(long)]
    pub wipe: bool,
    /// Leave the recordings alone
    #[arg(long)]
    pub keep_recordings: bool,
    /// Leave the change backups alone (they are the undo points)
    #[arg(long)]
    pub keep_backups: bool,
    /// Leave the runs database alone
    #[arg(long)]
    pub keep_runs_db: bool,
    /// Show what would be removed, change nothing
    #[arg(long)]
    pub dry_run: bool,
    /// Don't ask for confirmation
    #[arg(short = 'y', long)]
    pub yes: bool,
    #[arg(long)]
    pub json: bool,
    /// Print how much space the AI data takes and exit
    #[arg(long)]
    pub stats: bool,
}

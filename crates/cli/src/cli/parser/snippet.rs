//! `bssh snippet` subcommands.

use crate::models::SnippetRisk;
use clap::Subcommand;

#[derive(Subcommand)]
pub enum SnippetCommands {
    /// Save a new reusable snippet or multi-step runbook
    #[command(
        long_about = "Create a reusable parameterized shell snippet or runbook.\n\n\
            Use {{param_name}} placeholders in the body. Substituted values are\n\
            POSIX single-quoted automatically unless marked `:raw`.\n\n\
            Examples:\n\
              bssh snippet add disk-usage \"df -h\" --description \"Check disk space\" --tag ops\n\
              bssh snippet add tail-logs \"journalctl -u {{service}} -n {{lines}}\" --param lines:100\n\
              bssh snippet add restart-svc \"systemctl restart {{service}}\" --risk mutating --tag systemd"
    )]
    Add {
        /// Unique name for this snippet
        name: String,
        /// Command or runbook template body (use -- before flags like -h, or quote as one string)
        #[arg(required = true, num_args = 1..)]
        body: Vec<String>,
        /// Short human-readable description
        #[arg(short = 'd', long, value_name = "TEXT")]
        description: Option<String>,
        /// Tags for grouping and filtering (repeatable or comma-separated)
        #[arg(short = 't', long, value_name = "TAG", value_delimiter = ',')]
        tag: Vec<String>,
        /// Risk classification: readonly, mutating, or destructive
        #[arg(long, default_value = "readonly", value_parser = parse_risk, value_name = "RISK")]
        risk: SnippetRisk,
        /// Parameter declaration in the form name[:default][:raw] (repeatable)
        #[arg(short = 'p', long, value_name = "SPEC")]
        param: Vec<String>,
    },

    /// List saved snippets (filterable by tag or search query)
    List {
        /// Show only snippets with this tag
        #[arg(short = 't', long, value_name = "TAG")]
        tag: Option<String>,
        /// Filter snippets by substring match on name, description, body, or tags
        #[arg(short = 'q', long, value_name = "TEXT")]
        query: Option<String>,
        /// Output snippets as pretty-printed JSON
        #[arg(long)]
        json: bool,
    },

    /// Show full details, parameters, and body of a saved snippet
    Show {
        /// Snippet name or ID
        name: String,
        /// Output snippet details as JSON
        #[arg(long)]
        json: bool,
    },

    /// Edit an existing snippet's body, description, risk, tags, or parameters
    Edit {
        /// Snippet name or ID to edit
        name: String,
        /// Replace the snippet template body
        #[arg(long, value_name = "BODY")]
        body: Option<String>,
        /// Update the snippet description (pass empty string to clear)
        #[arg(short = 'd', long, value_name = "TEXT")]
        description: Option<String>,
        /// Update the risk classification (readonly, mutating, destructive)
        #[arg(long, value_parser = parse_risk, value_name = "RISK")]
        risk: Option<SnippetRisk>,
        /// Replace snippet tags (repeatable or comma-separated)
        #[arg(short = 't', long, value_name = "TAG", value_delimiter = ',')]
        tag: Option<Vec<String>>,
        /// Add or update parameter declarations (name[:default][:raw], repeatable)
        #[arg(short = 'p', long, value_name = "SPEC")]
        param: Vec<String>,
    },

    /// Delete a saved snippet
    #[command(alias = "rm")]
    Remove {
        /// Snippet name or ID to remove
        name: String,
    },

    /// Render and execute a saved snippet on one host or a tag fleet
    #[command(
        long_about = "Render a saved snippet with parameters and execute it over SSH.\n\n\
            Always previews the exact expanded command before running. Destructive\n\
            snippets and mutating snippets targeting more than one host require\n\
            confirmation unless --yes is passed.\n\n\
            Examples:\n\
              bssh snippet run tail-logs web-prod -p service=nginx -p lines=50\n\
              bssh snippet run restart-svc -t prod -p service=nginx --dry-run\n\
              bssh snippet run restart-svc -t prod -p service=nginx --yes"
    )]
    Run {
        /// Snippet name or ID to run
        name: String,
        /// Target connection name, alias, or hostname
        #[arg(conflicts_with_all = ["tag", "all"])]
        target: Option<String>,
        /// Run on all connections matching this tag
        #[arg(short = 't', long, value_name = "TAG", conflicts_with_all = ["target", "all"])]
        tag: Option<String>,
        /// Run on all saved connections in parallel
        #[arg(short = 'a', long, conflicts_with_all = ["target", "tag"])]
        all: bool,
        /// Parameter values as key=value (repeatable)
        #[arg(short = 'p', long, value_name = "KEY=VAL")]
        param: Vec<String>,
        /// Preview rendered command and target hosts without executing
        #[arg(long)]
        dry_run: bool,
        /// Skip the confirmation prompt for mutating multi-host or destructive snippets
        #[arg(short = 'y', long)]
        yes: bool,
        /// Kill the command after this many seconds (exit code 124)
        #[arg(long, value_name = "SECS", value_parser = clap::value_parser!(u64).range(1..))]
        timeout: Option<u64>,
        /// Keep at most this many bytes of stdout and of stderr per host
        #[arg(long, value_name = "BYTES", value_parser = clap::value_parser!(u64).range(1..))]
        max_output: Option<u64>,
    },

    /// Export saved snippets as portable JSON (stdout or file)
    Export {
        /// Write output to this file instead of stdout
        #[arg(short = 'o', long, value_name = "FILE")]
        output: Option<String>,
        /// Export only snippets matching this tag
        #[arg(short = 't', long, value_name = "TAG")]
        tag: Option<String>,
    },

    /// Import snippets from a JSON file
    Import {
        /// Path to the JSON file to import
        file: String,
        /// Overwrite existing snippets with matching names
        #[arg(long)]
        overwrite: bool,
    },
}

fn parse_risk(s: &str) -> Result<SnippetRisk, String> {
    SnippetRisk::parse(s).ok_or_else(|| {
        format!("invalid risk '{s}': expected readonly, mutating, or destructive")
    })
}

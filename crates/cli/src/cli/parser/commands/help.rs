//! Help text (`long_about` / `after_help`) for top-level `bssh` subcommands.

pub(super) const CONNECT_LONG_ABOUT: &str = "Open an SSH session to a saved connection.\n\n\
            The target is matched by name, alias, or hostname using fuzzy search.\n\
            Bayesian scoring ranks the best match from your usage history.\n\
            Override any stored setting with the optional flags below.\n\n\
            Examples:\n\
              bssh connect web-prod\n\
              bssh connect db01 -u admin -p 2222\n\
              bssh connect backend -k true -b bastion.corp";

pub(super) const ADD_LONG_ABOUT: &str = "Add a new named connection to the database.\n\n\
            The name is used as a friendly identifier for connect, upload, exec, etc.\n\
            Tags let you group related connections (e.g. --tags prod --tags eu-west).\n\n\
            Examples:\n\
              bssh add web-prod web.example.com -u deploy\n\
              bssh add db01 10.0.1.5 -p 2222 -k true -b bastion.corp\n\
              bssh add staging app.staging.internal -t staging -t backend";

pub(super) const LIST_LONG_ABOUT: &str = "Display all saved connections in the active environment.\n\n\
            Connections are ranked by Bayesian score (most-used first).\n\
            Use --tag to filter by group, --recent for recently used, --detailed for full info.\n\n\
            Examples:\n\
              bssh list\n\
              bssh list -t prod -d\n\
              bssh list --recent";

pub(super) const CONFIRM_LONG_ABOUT: &str = "A team member can edit a shared connection. When a sync changes its host, \
            port, user, bastion or Kerberos setting, bssh ignores the new route until you confirm it \
            (agent forwarding also stays off).\n\n\
            Examples:\n\
              bssh confirm db-prod\n\
              bssh connect db-prod      # asks y/N interactively, or points here";

pub(super) const EDIT_LONG_ABOUT: &str = "Modify fields on a saved connection.\n\n\
            Only the fields you pass are updated; everything else stays unchanged.\n\n\
            Examples:\n\
              bssh edit web-prod --user deploy --port 2222\n\
              bssh edit db01 --bastion new-bastion.corp\n\
              bssh edit staging --add-tags canary --remove-tags legacy";

pub(super) const CONFIG_LONG_ABOUT: &str = "Read or modify bssh global defaults.\n\n\
            Run with no flags to print current settings.\n\
            Pass one or more flags to update values.\n\n\
            Examples:\n\
              bssh config\n\
              bssh config --default-user deploy --use-kerberos true\n\
              bssh config --search-mode bayesian\n\
              bssh config --clear-bastion";

pub(super) const EXPORT_LONG_ABOUT: &str = "Serialize saved connections to JSON, TOML, or OpenSSH config format.\n\n\
            Writes to stdout by default; use -o to write to a file.\n\n\
            Examples:\n\
              bssh export --format json\n\
              bssh export --format ssh-config -o ~/.ssh/config.d/bssh\n\
              bssh export --format toml -t prod -o prod-hosts.toml";

pub(super) const DOCTOR_LONG_ABOUT: &str = "Run local health checks for bssh.\n\n\
            Verifies the active configuration, database initialization, SSH client availability,\n\
            optional SSH config path, ssh-agent environment, and Kerberos helper commands.\n\n\
            Examples:\n\
              bssh doctor\n\
              bssh --env staging doctor";

pub(super) const DUPLICATE_LONG_ABOUT: &str = "Create a copy of a saved connection with a different name.\n\
            All settings (host, port, bastion, tags, etc.) are preserved.\n\n\
            Example:\n\
              bssh duplicate web-prod web-staging";

pub(super) const PING_LONG_ABOUT: &str = "Attempt a TCP connect (and optional SSH handshake) to verify hosts are reachable.\n\
            Supports single host, all hosts (--all), or filtering by tag (-g/--tag).\n\n\
            Examples:\n\
              bssh ping web-prod\n\
              bssh ping --all\n\
              bssh ping -g prod -t 10";

pub(super) const IMPORT_LONG_ABOUT: &str = "Parse an OpenSSH config file or encrypted JSON backup and import each host as a connection.\n\
            Defaults to ~/.ssh/config when --file is omitted.\n\n\
            Imported keys: HostName, User, Port, IdentityFile, ProxyJump and ProxyCommand\n\
            (only 'ssh -W %h:%p <host>'). ProxyJump becomes the bastion: an alias defined in\n\
            the same file is resolved to its HostName/User/Port, 'none' means direct, and for a\n\
            chain only the first hop is kept (with a warning).\n\n\
            Examples:\n\
              bssh import\n\
              bssh import -f backup.enc --passphrase secret\n\
              bssh import --no-bastion";

pub(super) const SOURCE_LONG_ABOUT: &str = "Configure inventories that connections can be discovered from.\n\n\
            A source remembers how to find hosts (SSH config, Ansible, Tailscale, AWS, GCP).\n\
            Adding a source does not import anything: run `bssh source sync <NAME>` to\n\
            reconcile its hosts with the connections database.\n\n\
            Examples:\n\
              bssh source add prod aws --region eu-west-1 --profile work\n\
              bssh source add local ssh-config\n\
              bssh source add cloud gcp --project my-project\n\
              bssh source sync prod --dry-run\n\
              bssh source sync --all --prune";

pub(super) const TEAMS_LONG_ABOUT: &str = "bssh Teams: shared connections, encrypted on your devices.\n\n\
            The sync server stores only ciphertext. Team connections appear in\n\
            `bssh list` and `bssh connect` like any other host, and connecting to one\n\
            is recorded in the team's signed audit log at the next sync.\n\n\
            Your device keys are protected by a passphrase (prompted, or read from\n\
            BSSH_TEAMS_PASSPHRASE for scripts).";

pub(super) const TEAMS_AFTER_HELP: &str = "Examples:\n\
          bssh teams init --server https://teams.example.com --email you@example.com\n\
          bssh teams create platform\n\
          bssh teams share db-prod --team platform\n\
          bssh teams invite platform ana@example.com\n\
          bssh teams init --server https://teams.example.com --email ana@example.com --invite <TOKEN>\n\
          bssh teams init --server https://teams.example.com --email you@example.com --email-code <CODE>\n\
          bssh teams join <TOKEN> --fingerprint SHA256:...      (on Ana's machine)\n\
          bssh teams grant platform --fingerprint SHA256:...    (admin, Ana's device)\n\
          bssh teams sync";

pub(super) const ORG_LONG_ABOUT: &str = "An organization owns teams and, on servers with billing, their\n\
            subscription and seats. Seats are counted per organization: someone in\n\
            several of its teams takes one seat, and a pending invite holds one.\n\n\
            An organization has no name on the server; it is shown by its owners'\n\
            emails. Owners manage billing and owners, and create teams in it.";

pub(super) const ORG_AFTER_HELP: &str = "Examples:\n\
          bssh org list\n\
          bssh org show\n\
          bssh org owners add platform ana@example.com\n\
          bssh org billing --checkout --seats 8\n\
          bssh org billing --manage\n\
          bssh teams create infra --org platform";

pub(super) const AI_LONG_ABOUT: &str = "bssh AI: your agent gets your servers, not your keys.\n\n\
            `bssh ai mcp` is an MCP server for Claude Code, Codex, Cursor and other agents.\n\
            Every call is parsed, checked against a policy, run in a read-only jail or\n\
            approved by you, recorded and signed.";

pub(super) const AI_AFTER_HELP: &str = "Examples:\n\
          bssh ai install claude-code\n\
          bssh ai explain 'systemctl restart nginx && tail /var/log/x'\n\
          bssh ai setup -t staging\n\
          bssh ai approve --list\n\
          bssh ai log";

pub(super) const WORKSPACE_LONG_ABOUT: &str = "Inspect or remove saved Desktop Console workspace layouts.\n\n\
            Workspaces persist split-pane geometry, tab groups, and pinned host\n\
            references inside the active environment's database.\n\n\
            Examples:\n\
              bssh workspace list\n\
              bssh workspace list --json\n\
              bssh workspace remove oncall";

pub(super) const COMPLETIONS_LONG_ABOUT: &str = "Print a completion script to stdout.\n\
            Source or install it for your shell to enable tab-completion.\n\n\
            Examples:\n\
              bssh completions bash > ~/.local/share/bash-completion/completions/bssh\n\
              bssh completions zsh > ~/.zfunc/_bssh\n\
              bssh completions fish > ~/.config/fish/completions/bssh.fish";

pub(super) const CREDENTIALS_LONG_ABOUT: &str = "Store SSH passwords encrypted in the active environment.\n\n\
            Passwords are bound to the connection's route and are never included in\n\
            export, backup or team sync. Set BSSH_CREDENTIAL_PASSPHRASE for scripts.\n\
            Unlock caches the vault passphrase in this process; lock clears that cache.\n\n\
            Examples:\n\
              bssh credentials set web-prod\n\
              bssh credentials unlock\n\
              bssh credentials lock\n\
              bssh credentials list\n\
              bssh credentials forget web-prod";

pub(super) const HISTORY_LONG_ABOUT: &str = "Display a log of past SSH sessions.\n\
            Includes connection name, start time, duration, and exit status.\n\n\
            Examples:\n\
              bssh history\n\
              bssh history -c web-prod -n 50\n\
              bssh history --days 7 --failed";

pub(super) const REPLAY_LONG_ABOUT: &str = "Play back a recorded asciicast v2 session in the terminal.\n\
            Find session IDs with `bssh history` or `bssh history --grep <text>`.\n\n\
            Examples:\n\
              bssh replay 3f2a91c0\n\
              bssh replay 3f2a91c0 --speed 2.0 --idle-cap 1.0";

pub(super) const DESKTOP_LONG_ABOUT: &str = "Launch the bayesian-ssh desktop GUI application in the background (detached from terminal).\n\
            Prefers the native GPUI desktop binary when available, falling back to the legacy Tauri GUI.";

pub(super) const EXEC_LONG_ABOUT: &str = "Execute a one-off command over SSH without opening an interactive shell.\n\
            Supports single host, all hosts (--all), or filtering by tag (-t/--tag).\n\
            Use --dry-run to preview target hosts before running.\n\n\
            IMPORTANT: Use -- to separate the remote command from bssh flags.\n\n\
            Examples:\n\
              bssh exec web-prod -- uname -a\n\
              bssh exec --all --dry-run -- uptime\n\
              bssh exec -t prod -- systemctl status nginx\n\
              bssh exec --timeout 30 --max-output 65536 web-prod -- journalctl -n 1000";

pub(super) const UPLOAD_LONG_ABOUT: &str = "Transfer a local file or directory to one or more hosts, in parallel.\n\
            Uses SFTP for native connections and falls back to SCP automatically\n\
            when connecting through an interactive bastion.\n\n\
            Targets are comma-separated names/aliases/hosts, e.g. `web1,web2,db1`.\n\
            Use --all or -t/--tag to select many hosts without listing them.\n\n\
            Examples:\n\
              bssh upload web1,web2 ./app.tar.gz /opt/app/\n\
              bssh upload -t prod ./app.tar.gz /opt/app/\n\
              bssh upload --all --dry-run ./app.tar.gz /opt/app/\n\
              bssh upload web-prod -r ./config/ /etc/myapp/ --mode 0o600";

pub(super) const DOWNLOAD_LONG_ABOUT: &str = "Transfer a remote file or directory to the local machine.\n\
            Uses SFTP for native connections and falls back to SCP automatically\n\
            when connecting through an interactive bastion.\n\n\
            Examples:\n\
              bssh download web-prod /var/log/app.log ./app.log\n\
              bssh download db01 -r /backups/daily/ ./local-backups/";

pub(super) const FORWARD_LONG_ABOUT: &str = "Create an SSH local (-L) or remote (-R) port-forward tunnel.\n\
            With -L, traffic to the local bind address is tunneled to the remote target.\n\
            With -R, traffic to the remote bind address is tunneled back to a local target.\n\n\
            Spec format:\n\
              -L [bind_addr:]bind_port:remote_host:remote_port\n\
              -R [remote_bind:]remote_port:local_host:local_port\n\
            (bind address defaults to 127.0.0.1 when omitted; wrap IPv6 addresses in [brackets])\n\n\
            Examples:\n\
              bssh forward db01 -L 5432:localhost:5432\n\
              bssh forward web-prod -L 0.0.0.0:8080:internal-api:80\n\
              bssh forward app01 -R 8080:127.0.0.1:3000";

pub(super) const TUNNEL_LONG_ABOUT: &str = "Save and launch named SSH port-forwarding profiles (-L, -R, or -D).\n\n\
            Saved tunnels are stored in the active environment database and shared with\n\
            the desktop console. Bring up one or multiple tunnels together with `bssh tunnel up`.\n\n\
            Examples:\n\
              bssh tunnel add pg db01 -L 5432:localhost:5432 --description 'Prod Postgres'\n\
              bssh tunnel add webhook app01 -R 8080:127.0.0.1:3000\n\
              bssh tunnel add socks bastion -D 1080 --auto-reconnect\n\
              bssh tunnel list --host db01\n\
              bssh tunnel up pg socks\n\
              bssh tunnel remove pg";

pub(super) const PROXY_LONG_ABOUT: &str = "Open an SSH dynamic port-forward (-D style) acting as a local SOCKS5 proxy.\n\
            Point your browser or application to the local port to route traffic through the remote host.\n\n\
            Examples:\n\
              bssh proxy web-prod -D 1080\n\
              bssh socks bastion -D 9050 --bind 0.0.0.0";

pub(super) const ALIAS_LONG_ABOUT: &str = "Aliases let you refer to connections by shorter names.\n\n\
            Examples:\n\
              bssh alias add wp web-prod\n\
              bssh alias list\n\
              bssh alias remove wp";

pub(super) const CLOSE_LONG_ABOUT: &str = "Terminate running SSH sessions started by bssh.\n\
            With no arguments, lists currently active sessions.\n\n\
            Examples:\n\
              bssh close             # list active sessions\n\
              bssh close web-prod    # close one session\n\
              bssh kill --all -f     # force-close everything";

pub(super) const SNIPPET_LONG_ABOUT: &str = "Save reusable shell commands and multi-step runbooks with typed {{param}} placeholders.\n\n\
            Parameter values are POSIX single-quoted automatically unless marked `:raw`.\n\
            Run snippets against a single host or a tagged fleet with rendered previews and risk gates.\n\n\
            Examples:\n\
              bssh snippet add tail-logs \"journalctl -u {{service}} -n {{lines}}\" --param lines:100\n\
              bssh snippet list\n\
              bssh snippet run tail-logs web-prod -p service=nginx\n\
              bssh snippet export -o snippets.json";

pub(super) const WHY_LONG_ABOUT: &str = "Break down the Bayesian ranking score of a saved connection factor by factor.\n\
            Shows frequency prior, recency, success rate, and context likelihood ratios\n\
            (repository, hour of day, and previous connection).\n\n\
            Example:\n\
              bssh why web-prod";

pub(super) const DIAGNOSE_LONG_ABOUT: &str = "Analyze a failed command and its output using deterministic offline heuristics.\n\
            All command text, paths, and output are automatically scrubbed of secrets before analysis.\n\n\
            Examples:\n\
              bssh diagnose --command 'systemctl restart nginx' --exit-code 1 --output 'Failed to start nginx.service'\n\
              bssh diagnose --command 'curl http://127.0.0.1:8080' --exit-code 7 --output 'Connection refused' --json";

pub(super) const MUX_LONG_ABOUT: &str = "Generate POSIX shell snippets for remote session multiplexing.\n\n\
            `bssh mux probe` checks for `bssh-mux`, `tmux`, and `screen` in priority order.\n\
            `bssh mux attach` prints a POSIX single-quoted attach-or-create command with a\n\
            sanitized `bssh-<slug>` session name.\n\n\
            Examples:\n\
              bssh mux probe\n\
              bssh mux attach web-prod --backend tmux\n\
              bssh mux attach db01 --backend screen";

//! Rule table entries for container, Kubernetes, VCS, and network-service commands.

use super::super::globals::{
    DOCKER_GLOBALS, GIT_GLOBALS, HELM_GLOBALS, KUBECTL_GLOBALS, NO_GLOBALS,
};
use super::super::types::Rule;

pub(super) const RULES: &[Rule] = &[
    rule!(
        ["docker", "podman", "nerdctl"],
        DOCKER_GLOBALS,
        [
            case!("destructive", [Destructive], sub: &[
                "rm|rmi|kill|prune",
                "container rm|kill|prune",
                "image rm|prune",
                "volume rm|prune",
                "network rm|prune",
                "system prune",
                "builder prune",
                "buildx prune",
                "compose down|rm|kill",
                "stack rm",
                "service rm",
                "swarm leave",
                "node rm",
                "context rm",
                "secret rm",
                "config rm",
                "plugin rm",
            ]),
            case!("read", [Read], sub: &[
                "ps|images|logs|inspect|info|version|stats|top|port|diff|history|events|search|ls",
                "container ls|ps|list|logs|inspect|stats|top|port|diff",
                "image ls|list|inspect|history",
                "network ls|list|inspect",
                "volume ls|list|inspect",
                "system df|info|events",
                "compose ps|logs|ls|config|images|top|port|version|events",
                "context ls|show|inspect",
                "node ls|inspect|ps",
                "service ls|ps|inspect|logs",
                "stack ls|ps|services",
                "secret ls|inspect",
                "config ls|inspect",
                "plugin ls",
                "buildx ls|inspect|du",
            ]),
            case!("service change", [ServiceChange], sub: &[
                "start|stop|restart|pause|unpause",
                "container start|stop|restart|pause|unpause",
                "compose start|stop|restart|pause|unpause|up|create",
                "service scale|update|rollback",
                "stack deploy",
                "node update",
            ]),
            case!("pull", [Write, Network], sub: &["pull", "image pull", "build", "image build", "compose pull", "compose build", "buildx build", "login", "logout"]),
            case!("create", [Write], sub: &["volume create", "network create", "create", "container create", "update", "rename", "tag", "image tag"]),
            case!("push", [Network, ExfilRisk], sub: &["push", "image push", "compose push", "manifest push"]),
            case!("copy", [Write], sub: &["cp", "container cp", "commit", "save", "load", "import", "export"]),
        ]
    ),
    rule!(
        ["kubectl", "oc"],
        KUBECTL_GLOBALS,
        [
            case!("delete", [Destructive], sub: &["delete", "drain"]),
            case!("read", [Read], sub: &[
                "get|describe|logs|top|api-resources|api-versions|version|cluster-info|explain|diff|events|wait",
                "auth can-i|whoami",
                "rollout status|history",
                "config view|current-context|get-contexts|get-clusters|get-users",
            ]),
            case!("rollout", [ServiceChange], sub: &["rollout restart|undo|pause|resume", "scale", "cordon", "uncordon", "taint", "autoscale"]),
            case!("change", [Write], sub: &["apply", "patch", "edit", "replace", "annotate", "label", "set", "create", "expose", "config use-context", "config set-context", "config set", "config unset", "config delete-context", "certificate approve", "certificate deny"]),
        ]
    ),
    rule!(
        ["helm"],
        HELM_GLOBALS,
        [
            case!("uninstall", [Destructive], sub: &["uninstall|delete", "repo remove"]),
            case!("read", [Read], sub: &["list|ls|status|get|history|show|search|version|env|template|lint|verify;repo list;dependency list;dep list;plugin list"]),
            case!("change", [ServiceChange], sub: &["install|upgrade|rollback|test"]),
            case!("fetch", [Write, Network], sub: &["repo add|update|index;pull;package;dependency update|build;dep update|build"]),
            case!("push", [Network, ExfilRisk], sub: &["push", "registry login"]),
        ]
    ),
    rule!(
        ["git"],
        GIT_GLOBALS,
        [
            case!("clean", [Destructive], sub: &["clean|gc|prune|filter-branch|filter-repo|rm|update-ref|replace"]),
            case!("reset hard", [Destructive], sub: &["reset"], has: &["--hard", "--merge", "--keep"]),
            case!("branch delete", [Destructive], sub: &["branch|tag"], has: &["-d", "-D", "--delete"]),
            case!("branch change", [Write], sub: &["branch|tag"], has: &["-m", "-M", "-c", "-C", "-u", "-f", "--force", "--set-upstream-to", "--unset-upstream", "--edit-description", "--move", "--copy"]),
            case!("push force", [Destructive, Network, ExfilRisk], sub: &["push"], has: &["--force", "-f", "--force-with-lease", "--delete", "-d", "--mirror", "--prune", ":*"]),
            case!("push", [Network, ExfilRisk], sub: &["push|send-email"]),
            case!("network", [Write, Network], sub: &["clone|fetch|pull|submodule|lfs"]),
            case!("remote read", [Network], sub: &["ls-remote"]),
            case!("config read", [Read], sub: &["config"], has: &["--get", "--get-all", "--get-regexp", "--get-urlmatch", "--list", "-l", "--show-origin", "--show-scope"], lacks: &["--add", "--unset", "--unset-all", "--replace-all", "--edit", "-e", "--rename-section", "--remove-section", "--file", "-f", "--global", "--system"]),
            case!("read", [Read], sub: &[
                "status|log|diff|show|ls-files|ls-tree|rev-parse|rev-list|describe|blame|annotate|grep|shortlog|whatchanged|cat-file|name-rev|count-objects|diff-tree|diff-index|diff-files|show-ref|show-branch|merge-base|for-each-ref|check-ignore|var|verify-commit|verify-tag|version|help|fsck|cherry|range-diff|show-index|get-tar-commit-id",
                "remote show|get-url",
                "remote $",
                "stash list|show",
                "worktree list",
                "submodule status",
                "branch|tag $",
                "reflog $|show|exists",
            ], lacks: &["--output", "--ext-diff", "--textconv", "--no-index", "--lost-found", "--exec", "--upload-pack", "--open-files-in-pager", "-O"]),
            case!("branch list", [Read], sub: &["branch|tag"], has: &["-l", "--list", "-a", "-r", "-v", "-vv", "--contains", "--merged", "--no-merged", "--show-current", "--points-at"]),
            case!("write", [Write], sub: &["add|commit|checkout|switch|restore|merge|rebase|cherry-pick|revert|apply|am|mv|stash|init|config|tag|branch|reset|notes|worktree|bisect|sparse-checkout|maintenance|pack-refs|repack|remote|rerere|submodule|commit-tree|update-index|write-tree|hash-object|mktag|mktree|symbolic-ref|pull"], lacks: &["--exec", "-x"]),
        ]
    ),
    rule!(
        ["nginx"],
        NO_GLOBALS,
        [
            case!("test", [Read], has: &["-t", "-T", "-v", "-V", "-h", "-?"], lacks: &["-s"]),
            case!("signal", [ServiceChange]),
        ]
    ),
    rule!(
        ["apachectl", "apache2ctl", "httpd", "apache2"],
        NO_GLOBALS,
        [
            case!("test", [Read], has: &["configtest", "status", "fullstatus", "-t", "-S", "-M", "-v", "-V", "-l", "-L", "-h"], lacks: &["-k", "start", "stop", "restart", "graceful", "graceful-stop"]),
            case!("signal", [ServiceChange]),
        ]
    ),
    rule!(
        ["haproxy"],
        NO_GLOBALS,
        [
            case!("check", [Read], has: &["-c", "-v", "-vv"], lacks: &["-D", "-sf", "-st", "-x", "-W", "-db"]),
            case!("start", [ServiceChange])
        ]
    ),
    rule!(
        ["sshd"],
        NO_GLOBALS,
        [
            case!("check", [Read], has: &["-t", "-T"], lacks: &["-D", "-d"]),
            case!("start", [ServiceChange])
        ]
    ),
    rule!(
        ["visudo"],
        NO_GLOBALS,
        [
            case!("check", [Read], has: &["-c", "--check"], lacks: &["-s"]),
            case!("edit", [Write, Privilege])
        ]
    ),
    rule!(
        ["ufw"],
        &[("--dry-run", false)],
        [
            case!("destructive", [Destructive, ServiceChange], sub: &["reset|delete|--force"]),
            case!("read", [Read], sub: &["status|show|version;app list|info"]),
            case!("change", [ServiceChange]),
        ]
    ),
    rule!(
        ["firewall-cmd"],
        NO_GLOBALS,
        [
            case!("read", [Read], has: &["--list-*", "--get-*", "--query-*", "--state", "--info-*", "--version", "--check-config", "--help"], lacks: &["--add*", "--remove*", "--reload", "--set*", "--panic*", "--runtime-to-permanent", "--complete-reload", "--new*", "--delete*", "--load-zone-defaults", "--lockdown-*", "--change*", "--direct", "--policy"]),
            case!("change", [ServiceChange]),
        ]
    ),
    rule!(
        [
            "iptables",
            "ip6tables",
            "iptables-legacy",
            "ip6tables-legacy",
            "iptables-nft",
            "ip6tables-nft",
            "ebtables",
            "arptables"
        ],
        NO_GLOBALS,
        [
            case!("flush", [Destructive, ServiceChange], has: &["-F", "--flush", "-X", "--delete-chain", "-P", "--policy"]),
            case!("list", [Read], has: &["-L", "--list", "-S", "--list-rules", "-C", "--check"], lacks: &["-A", "--append", "-I", "--insert", "-D", "--delete", "-R", "--replace", "-N", "--new-chain", "-E", "--rename-chain", "-Z", "--zero"]),
            case!("change", [ServiceChange]),
        ]
    ),
    rule!(
        ["nft"],
        &[
            ("-n", false),
            ("-a", false),
            ("-s", false),
            ("-j", false),
            ("--json", false),
            ("-t", false),
            ("-nn", false)
        ],
        [
            case!("flush", [Destructive, ServiceChange], sub: &["flush|destroy|delete"]),
            case!("list", [Read], sub: &["list|monitor|describe|--version"]),
            case!("change", [ServiceChange], sub: &["add|create|insert|replace|rename|reset|import|-f|--file|-i|--interactive"]),
        ]
    ),
    rule!(
        ["chronyc"],
        &[
            ("-n", false),
            ("-4", false),
            ("-6", false),
            ("-h", true),
            ("-p", true),
            ("-a", false)
        ],
        [
            case!("read", [Read], sub: &["tracking|sources|sourcestats|activity|ntpdata|serverstats|rtcdata|selectdata|clients|smoothing|authdata|waitsync|help|manual"]),
            case!("change", [ServiceChange]),
        ]
    ),
    rule!(
        ["ntpq"],
        NO_GLOBALS,
        [
            case!("read", [Read], has: &["-p", "--peers", "-c", "--command", "-n"], lacks: &["-i", "--interactive"])
        ]
    ),
    rule!(
        ["mysqladmin"],
        &[
            ("-u", true),
            ("-p", false),
            ("-h", true),
            ("-P", true),
            ("--user", true),
            ("--host", true),
            ("--port", true),
            ("-S", true),
            ("--socket", true)
        ],
        [
            case!("read", [Read], sub: &["status|ping|version|variables|processlist|extended-status|proc|stat"])
        ]
    ),
    rule!(
        ["docker-compose"],
        &[
            ("-f", true),
            ("--file", true),
            ("-p", true),
            ("--project-name", true),
            ("--project-directory", true),
            ("--profile", true),
            ("--env-file", true),
            ("-H", true),
            ("--host", true),
            ("--context", true),
            ("--ansi", true),
            ("--verbose", false),
            ("--no-ansi", false),
            ("--compatibility", false)
        ],
        [
            case!("destructive", [Destructive], sub: &["down|rm|kill"]),
            case!("read", [Read], sub: &["ps|logs|config|images|top|port|version|events|ls"]),
            case!("service change", [ServiceChange], sub: &["start|stop|restart|pause|unpause|up|create|scale"]),
            case!("pull", [Write, Network], sub: &["pull|build"]),
            case!("push", [Network, ExfilRisk], sub: &["push"]),
        ]
    ),
];

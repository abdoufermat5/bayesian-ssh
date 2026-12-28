//! Rule table entries for system, service, and package-management commands.

use super::super::globals::{
    APT_GLOBALS, NO_GLOBALS, NPM_GLOBALS, SUPERVISOR_GLOBALS, SYSTEMCTL_GLOBALS,
};
use super::super::types::Rule;

pub(super) const RULES: &[Rule] = &[
    rule!(
        ["systemctl"],
        SYSTEMCTL_GLOBALS,
        [
            case!("poweroff", [Destructive], sub: &["poweroff|reboot|halt|kexec|suspend|hibernate|hybrid-sleep|suspend-then-hibernate|soft-reboot|rescue|emergency|exit|default|kill|clean|isolate"]),
            case!("read", [Read], sub: &[
                "status|show|cat|help|get-default|is-*|list-*|show-environment|show-types",
                "$",
            ]),
            case!("service change", [ServiceChange], sub: &[
                "start|stop|restart|reload|try-restart|reload-or-restart|try-reload-or-restart|condrestart|force-reload|enable|disable|mask|unmask|reenable|daemon-reload|daemon-reexec|reset-failed|freeze|thaw|preset|preset-all|set-default|import-environment|set-environment|unset-environment|link|revert|add-wants|add-requires|edit|set-property|switch-root|bind|mount-image",
            ]),
        ]
    ),
    rule!(
        ["journalctl"],
        NO_GLOBALS,
        [
            case!("maintenance", [Write], has: &["--vacuum-size", "--vacuum-time", "--vacuum-files", "--rotate", "--flush", "--sync", "--relinquish-var", "--smart-relinquish-var", "--setup-keys", "--update-catalog", "--cursor-file"]),
            case!("read", [Read]),
        ]
    ),
    rule!(
        ["loginctl"],
        &[
            ("--no-pager", false),
            ("--no-legend", false),
            ("-a", false),
            ("--all", false),
            ("-l", false),
            ("--full", false),
            ("-H", true),
            ("--host", true),
            ("-o", true),
            ("--output", true),
            ("-n", true),
            ("--lines", true),
            ("-p", true),
            ("--property", true)
        ],
        [
            case!("read", [Read], sub: &["list-*|show-*|status|session-status|user-status|seat-status|show-session|show-user|show-seat;$"]),
        ]
    ),
    rule!(
        ["timedatectl", "hostnamectl", "localectl"],
        &[
            ("--no-pager", false),
            ("-H", true),
            ("--host", true),
            ("-p", true),
            ("--property", true),
            ("--value", false),
            ("-a", false),
            ("--all", false)
        ],
        [case!("read", [Read], sub: &["status|show|list-*;$"]),]
    ),
    rule!(
        ["resolvectl", "systemd-resolve"],
        &[
            ("--no-pager", false),
            ("-4", false),
            ("-6", false),
            ("-i", true),
            ("--interface", true),
            ("-t", true),
            ("--type", true),
            ("-c", true),
            ("--class", true)
        ],
        [
            case!("read", [Read, Network], sub: &["query|status|statistics|show-cache|show-server-state|service|openpgp|tlsa;$"], lacks: &["--flush-caches", "--reset-statistics", "--reset-server-features"]),
        ]
    ),
    rule!(
        ["networkctl"],
        &[
            ("--no-pager", false),
            ("--no-legend", false),
            ("-a", false),
            ("--all", false),
            ("-s", false),
            ("--stats", false)
        ],
        [case!("read", [Read], sub: &["list|status|lldp;$"])]
    ),
    rule!(
        ["coredumpctl"],
        &[("--no-pager", false), ("--no-legend", false), ("-1", false)],
        [
            case!("read", [Read], sub: &["list|info"], lacks: &["-o", "--output", "-D", "--directory"])
        ]
    ),
    rule!(
        ["busctl"],
        &[
            ("--no-pager", false),
            ("--no-legend", false),
            ("--user", false),
            ("--system", false),
            ("--list", false),
            ("-l", false),
            ("--acquired", false),
            ("--activatable", false),
            ("--unique", false)
        ],
        [case!("read", [Read], sub: &["list|status|tree|introspect|monitor|capture"])]
    ),
    rule!(
        ["systemd-analyze"],
        &[
            ("--no-pager", false),
            ("--user", false),
            ("--system", false),
            ("--man", false),
            ("-H", true),
            ("--host", true)
        ],
        [
            case!("read", [Read], sub: &["time|blame|critical-chain|plot|dot|dump|verify|calendar|timespan|timestamp|security|cat-config|unit-paths|exit-status|syscall-filter|condition;$"])
        ]
    ),
    rule!(
        ["supervisorctl"],
        SUPERVISOR_GLOBALS,
        [
            case!("read", [Read], sub: &["status|tail|avail|version|pid|maintail|help"]),
            case!("service change", [ServiceChange], sub: &["start|stop|restart|reload|update|add|remove|signal|reread|shutdown|clear|fg"]),
        ]
    ),
    rule!(
        ["pm2"],
        NO_GLOBALS,
        [
            case!("read", [Read], sub: &["list|ls|status|jlist|prettylist|logs|describe|show|info|monit|env|ping|report|--version"], lacks: &["--flush"]),
            case!("destructive", [Destructive], sub: &["delete|del|kill|flush|unstartup|uninstall"]),
            case!("service change", [ServiceChange], sub: &["start|stop|restart|reload|gracefulReload|scale|reset|save|startup|resurrect|update"]),
        ]
    ),
    rule!(
        ["crontab"],
        NO_GLOBALS,
        [
            case!("remove", [Destructive], has: &["-r", "--remove"]),
            case!("list", [Read], has: &["-l", "--list"], lacks: &["-e", "-i"]),
            case!("edit", [Write]),
        ]
    ),
    rule!(
        ["apt", "apt-get", "aptitude"],
        APT_GLOBALS,
        [
            case!("remove", [Destructive, Write], sub: &["remove|purge|autoremove|autopurge|erase"]),
            case!("read", [Read], sub: &["list|show|search|policy|depends|rdepends|showpkg|madison|pkgnames|stats|check|why|why-not|--version|-v|help"]),
            case!("install", [Write, Network], sub: &["install|update|upgrade|dist-upgrade|full-upgrade|reinstall|source|build-dep|download|safe-upgrade|forget-new|changelog|satisfy"]),
            case!("clean", [Write], sub: &["clean|autoclean|edit-sources|auto-clean"]),
        ]
    ),
    rule!(
        ["apt-cache"],
        NO_GLOBALS,
        [case!("read", [Read], lacks: &["gencaches", "add", "-p", "-s"])]
    ),
    rule!(
        ["dpkg"],
        NO_GLOBALS,
        [
            case!("remove", [Destructive, Write], has: &["-r", "-P", "--remove", "--purge"]),
            case!("install", [Write], has: &["-i", "--install", "--unpack", "--configure", "--triggers-only", "--set-selections", "--clear-selections", "--add-architecture", "--remove-architecture", "--force-*", "--clear-avail", "--merge-avail", "--update-avail", "--forget-old-unavail"]),
            case!("read", [Read], has: &["-l", "-L", "-s", "-S", "-p", "-V", "--list", "--listfiles", "--status", "--search", "--print-avail", "--get-selections", "--print-architecture", "--print-foreign-architectures", "--version", "--verify", "--audit", "-C", "-I", "--info", "--contents", "-c"]),
        ]
    ),
    rule!(
        ["rpm"],
        NO_GLOBALS,
        [
            case!("query", [Read], has: &["-q", "--query", "-V", "--verify", "--version", "--showrc"], lacks: &["--erase", "--install", "--upgrade", "--freshen", "--import", "--rebuilddb", "--initdb", "--eval"]),
            case!("erase", [Destructive, Write], has: &["-e", "--erase"]),
            case!("install", [Write], has: &["-i", "-U", "-F", "--install", "--upgrade", "--freshen", "--import", "--rebuilddb", "--initdb"]),
        ]
    ),
    rule!(
        ["yum", "dnf", "microdnf", "dnf5"],
        &[
            ("-y", false),
            ("--assumeyes", false),
            ("-q", false),
            ("--quiet", false),
            ("-C", false),
            ("--cacheonly", false),
            ("--refresh", false),
            ("--nogpgcheck", false),
            ("--enablerepo", true),
            ("--disablerepo", true),
            ("--setopt", true),
            ("-x", true),
            ("--exclude", true),
            ("--releasever", true),
            ("--assumeno", false),
            ("--best", false),
            ("--allowerasing", false),
            ("--skip-broken", false),
            ("-e", true),
            ("--errorlevel", true)
        ],
        [
            case!("remove", [Destructive, Write], sub: &["remove|erase|autoremove|remove-*|rm"]),
            case!("read", [Read], sub: &["list|info|search|provides|whatprovides|repolist|repoinfo|deplist|check|repoquery|version|help|updateinfo|alias|needs-restarting|leaves;history list|info|summary|userinstalled;module list|info;group list|info|summary;repo list|info"]),
            case!("check-update", [Read, Network], sub: &["check-update|check-upgrade"]),
            case!("install", [Write, Network], sub: &["install|update|upgrade|reinstall|downgrade|distro-sync|distribution-synchronization|makecache|groupinstall|swap|mark|clean|upgrade-minimal|update-minimal|offline|system-upgrade|config-manager|copr|reposync|download|builddep;group install;module install|enable|disable;history undo|redo|rollback"]),
        ]
    ),
    rule!(
        ["zypper"],
        &[
            ("-n", false),
            ("--non-interactive", false),
            ("-q", false),
            ("--quiet", false),
            ("--no-refresh", false),
            ("-x", false),
            ("--xmlout", false)
        ],
        [
            case!("remove", [Destructive, Write], sub: &["remove|rm"]),
            case!("read", [Read], sub: &["search|se|info|if|list-updates|lu|repos|lr|packages|pa|patches|lp|patch-check|pchk|products|pd|versioncmp|vcmp|needs-rebooting|ps|verify|ve"]),
            case!("install", [Write, Network], sub: &["install|in|update|up|dist-upgrade|dup|refresh|ref|addrepo|ar|removerepo-no|patch|source-install|si"]),
        ]
    ),
    rule!(
        ["apk"],
        &[
            ("-q", false),
            ("--quiet", false),
            ("-v", false),
            ("--verbose", false),
            ("--no-cache", false),
            ("--update", false),
            ("-U", false),
            ("-p", true),
            ("--root", true),
            ("--repository", true),
            ("-X", true)
        ],
        [
            case!("remove", [Destructive, Write], sub: &["del"]),
            case!("read", [Read], sub: &["info|list|search|policy|version|stats|dot|audit"]),
            case!("install", [Write, Network], sub: &["add|update|upgrade|fix|cache|fetch|verify-no"]),
        ]
    ),
    rule!(
        ["pacman"],
        NO_GLOBALS,
        [
            case!("remove", [Destructive, Write], has: &["-R", "--remove"]),
            case!("query", [Read], has: &["-Q", "--query", "-V", "--version", "-h", "--help"], lacks: &["-S", "-U", "-R", "--sync", "--upgrade"]),
            case!("sync", [Write, Network], has: &["-S", "-U", "--sync", "--upgrade", "-D", "--database", "-F", "--files"]),
        ]
    ),
    rule!(
        ["snap"],
        NO_GLOBALS,
        [
            case!("remove", [Destructive, Write], sub: &["remove|abort|disconnect|unalias|forget"]),
            case!("read", [Read], sub: &["list|info|find|version|services|changes|change|connections|interfaces|logs|get|model|warnings|known|help|--version"]),
            case!("install", [Write, Network], sub: &["install|refresh|download|set|connect|start|stop|restart|enable|disable|revert|switch|alias|save|restore|run-no"]),
        ]
    ),
    rule!(
        ["brew"],
        NO_GLOBALS,
        [
            case!("uninstall", [Destructive, Write], sub: &["uninstall|remove|rm|cleanup|untap|unlink"]),
            case!("read", [Read], sub: &["list|ls|info|search|outdated|deps|uses|config|doctor|leaves|log|desc|missing|commands|help;services list"]),
            case!("install", [Write, Network], sub: &["install|upgrade|update|reinstall|tap|link|pin|unpin|fetch;services start|stop|restart"]),
        ]
    ),
    rule!(
        ["pip", "pip3", "pipx"],
        &[
            ("-q", false),
            ("--quiet", false),
            ("-v", false),
            ("--verbose", false),
            ("--disable-pip-version-check", false),
            ("--no-input", false),
            ("--isolated", false),
            ("--python", true)
        ],
        [
            case!("uninstall", [Destructive, Write], sub: &["uninstall"]),
            case!("read", [Read], sub: &["list|show|freeze|check|debug|inspect|help|hash;config list|get;cache dir|info|list;index versions"]),
            case!("install", [Write, Network], sub: &["install|download|wheel|upgrade|reinstall|inject;cache purge|remove|clear;config set|unset|edit"]),
        ]
    ),
    rule!(
        ["npm", "pnpm", "yarn"],
        NPM_GLOBALS,
        [
            case!("uninstall", [Destructive, Write], sub: &["uninstall|remove|rm|un|unlink|prune;cache clean|rm"]),
            case!("read", [Read], sub: &["ls|list|ll|la|outdated|view|info|show|v|audit|prefix|root|bin|why|explain|doctor|ping|search|help|whoami|fund;config get|list;owner ls;team ls;access ls;dist-tag ls"], lacks: &["fix", "--fix"]),
            case!("install", [Write, Network], sub: &["install|i|add|ci|update|up|upgrade|link|publish|dedupe|rebuild|init|set|login|logout|adduser|deprecate|pack|version;config set|delete;cache add;dist-tag add|rm;owner add|rm"]),
        ]
    ),
    rule!(
        ["gem"],
        NO_GLOBALS,
        [
            case!("uninstall", [Destructive, Write], sub: &["uninstall|cleanup"]),
            case!("read", [Read], sub: &["list|info|search|environment|contents|query|dependency|which|help|--version|outdated|specification|stale|sources"]),
            case!("install", [Write, Network], sub: &["install|update|fetch|push|pristine|sources"]),
        ]
    ),
    rule!(
        ["cargo"],
        NO_GLOBALS,
        [
            case!("uninstall", [Destructive, Write], sub: &["uninstall"]),
            case!("install", [Write, Network], sub: &["install|publish|login|add|update|fetch"]),
            case!("read", [Read], sub: &["version|tree|metadata|search|pkgid|locate-project|verify-project|help"]),
        ]
    ),
    rule!(
        ["userdel", "groupdel", "deluser", "delgroup"],
        NO_GLOBALS,
        [case!("account removal", [Destructive, Privilege])]
    ),
];

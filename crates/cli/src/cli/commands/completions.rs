use crate::config::AppConfig;
use crate::database::{Database, RankContext};
use anyhow::Result;
use clap::CommandFactory;
use clap_complete::{Shell, generate};
use std::io::{self, Write};

const MAX_COMPLETION_CANDIDATES: usize = 50;

pub async fn execute(shell: Shell, _config: AppConfig) -> Result<()> {
    let mut app = crate::cli::Cli::command();
    let mut out = io::stdout();

    generate(shell, &mut app, "bayesian-ssh", &mut out);
    write_dynamic_hook(shell, &mut out)?;

    Ok(())
}

/// Emit newline-delimited completion candidates in Bayesian rank order.
pub async fn complete(
    kind: String,
    prefix: Option<String>,
    describe: bool,
    config: AppConfig,
) -> Result<()> {
    let lines = complete_candidates(&kind, prefix.as_deref(), describe, &config)?;
    let mut out = io::stdout().lock();
    for line in lines {
        writeln!(out, "{line}")?;
    }
    Ok(())
}

pub fn complete_candidates(
    kind: &str,
    prefix: Option<&str>,
    describe: bool,
    config: &AppConfig,
) -> Result<Vec<String>> {
    let prefix = prefix.unwrap_or("").trim();
    match kind {
        "hosts" => {
            let db = Database::new(config)?;
            let ctx = if config.prediction.enabled {
                RankContext::current(&db, config)
            } else {
                RankContext::default()
            };
            let conns = if prefix.is_empty() {
                db.predict(&ctx, MAX_COMPLETION_CANDIDATES)?
                    .into_iter()
                    .map(|p| p.connection)
                    .collect()
            } else {
                db.search_connections_ctx(
                    prefix,
                    MAX_COMPLETION_CANDIDATES,
                    "bayesian",
                    Some(&ctx),
                )?
            };
            Ok(conns
                .into_iter()
                .map(|c| {
                    if describe {
                        format!("{}\t{}@{}", c.name, c.user, c.host)
                    } else {
                        c.name
                    }
                })
                .collect())
        }
        "tags" => {
            let db = Database::new(config)?;
            let needle = prefix.to_lowercase();
            Ok(db
                .list_tags()?
                .into_iter()
                .filter(|t| needle.is_empty() || t.to_lowercase().starts_with(&needle))
                .take(MAX_COMPLETION_CANDIDATES)
                .collect())
        }
        "envs" => {
            let needle = prefix.to_lowercase();
            let envs = crate::cli::commands::env::list_environment_names();
            Ok(envs
                .into_iter()
                .filter(|e| needle.is_empty() || e.to_lowercase().starts_with(&needle))
                .take(MAX_COMPLETION_CANDIDATES)
                .collect())
        }
        _ => Ok(Vec::new()),
    }
}

fn write_dynamic_hook(shell: Shell, out: &mut dyn Write) -> io::Result<()> {
    match shell {
        Shell::Bash => out.write_all(BASH_DYNAMIC_HOOK.as_bytes()),
        Shell::Zsh => out.write_all(ZSH_DYNAMIC_HOOK.as_bytes()),
        Shell::Fish => out.write_all(FISH_DYNAMIC_HOOK.as_bytes()),
        _ => Ok(()),
    }
}

const BASH_DYNAMIC_HOOK: &str = r#"
# Bayesian-ranked dynamic host & tag completion for bssh / bayesian-ssh
_bssh_dynamic_complete() {
    local cur prev subcmd
    cur="${COMP_WORDS[COMP_CWORD]}"
    prev="${COMP_WORDS[COMP_CWORD-1]}"
    subcmd="${COMP_WORDS[1]}"

    if [[ "$prev" == "-t" || "$prev" == "--tag" ]]; then
        COMPREPLY=( $(compgen -W "$(bayesian-ssh _complete tags "$cur" 2>/dev/null)" -- "$cur") )
        return 0
    fi

    if [[ "$subcmd" == "env" && "${COMP_WORDS[2]}" == "use" ]]; then
        COMPREPLY=( $(compgen -W "$(bayesian-ssh _complete envs "$cur" 2>/dev/null)" -- "$cur") )
        return 0
    fi

    case "$subcmd" in
        connect|c|show|edit|remove|rm|ping|why|exec|forward|transfer|upload|duplicate|confirm|proxy)
            if [[ "$cur" != -* ]]; then
                local IFS=$'\n'
                COMPREPLY=( $(bayesian-ssh _complete hosts "$cur" 2>/dev/null) )
                return 0
            fi
            ;;
    esac

    _bayesian-ssh "$@"
}
complete -F _bssh_dynamic_complete -o nosort -o bashdefault -o default bayesian-ssh bssh
"#;

const ZSH_DYNAMIC_HOOK: &str = r#"
# Bayesian-ranked dynamic host & tag completion for bssh / bayesian-ssh
_bssh_complete_hosts() {
    local -a raw names descs
    local line name desc
    raw=("${(@f)$(bayesian-ssh _complete hosts --describe "${PREFIX}" 2>/dev/null)}")
    for line in "${raw[@]}"; do
        [[ -z "$line" ]] && continue
        name="${line%%$'\t'*}"
        desc="${line#*$'\t'}"
        names+=("$name")
        descs+=("${name} -- ${desc}")
    done
    (( ${#names} )) && compadd -V bssh-hosts -d descs -a names
}

_bssh_complete_tags() {
    local -a tags
    tags=("${(@f)$(bayesian-ssh _complete tags "${PREFIX}" 2>/dev/null)}")
    (( ${#tags} )) && compadd -V bssh-tags -a tags
}

_bssh_dynamic_dispatch() {
    local prev="${words[CURRENT-1]}"
    local subcmd="${words[2]}"
    if [[ "$prev" == "-t" || "$prev" == "--tag" ]]; then
        _bssh_complete_tags
        return
    fi
    case "$subcmd" in
        connect|c|show|edit|remove|rm|ping|why|exec|forward|transfer|upload|duplicate|confirm|proxy)
            if [[ "${words[CURRENT]}" != -* ]]; then
                _bssh_complete_hosts
                return
            fi
            ;;
    esac
    _bayesian-ssh "$@"
}
compdef _bssh_dynamic_dispatch bayesian-ssh bssh
"#;

const FISH_DYNAMIC_HOOK: &str = r#"
# Bayesian-ranked dynamic host & tag completion for bssh / bayesian-ssh (preserves rank order with -k)
for __bssh_bin in bayesian-ssh bssh
    complete -c $__bssh_bin -k -f \
        -n '__fish_seen_subcommand_from connect c show edit remove rm ping why exec forward transfer upload duplicate confirm proxy' \
        -a '(bayesian-ssh _complete hosts --describe (commandline -ct) 2>/dev/null)'
    complete -c $__bssh_bin -f -s t -l tag \
        -a '(bayesian-ssh _complete tags (commandline -ct) 2>/dev/null)'
end
"#;

#[cfg(test)]
mod tests {
    use super::complete_candidates;
    use crate::config::AppConfig;
    use crate::database::Database;
    use crate::models::{Connection, Session};
    use tempfile::tempdir;

    #[test]
    fn complete_hosts_respects_bayesian_rank_order() {
        let dir = tempdir().unwrap();
        let config = AppConfig {
            database_path: dir.path().join("test.db"),
            ..Default::default()
        };
        let db = Database::new(&config).unwrap();

        let alpha = Connection::new("alpha-web".into(), "10.0.0.1".into(), "root".into(), 22);
        let mut zeta = Connection::new("zeta-web".into(), "10.0.0.2".into(), "root".into(), 22);
        zeta.add_tag("prod".into());
        db.add_connection(&alpha).unwrap();
        db.add_connection(&zeta).unwrap();

        // Use zeta-web heavily so it outranks alpha-web despite alphabetical order.
        for _ in 0..5 {
            let mut s = Session::new(zeta.clone());
            s.mark_terminated(0);
            db.add_session(&s).unwrap();
        }
        zeta.update_last_used();
        db.touch_connection(&zeta).unwrap();

        let hosts = complete_candidates("hosts", None, false, &config).unwrap();
        assert_eq!(hosts[0], "zeta-web");
        assert_eq!(hosts[1], "alpha-web");

        let described = complete_candidates("hosts", Some("zeta"), true, &config).unwrap();
        assert_eq!(described, vec!["zeta-web\troot@10.0.0.2"]);

        let tags = complete_candidates("tags", Some("pr"), false, &config).unwrap();
        assert_eq!(tags, vec!["prod"]);
    }
}

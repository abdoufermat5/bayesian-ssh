//! Network transfer (`curl`, `wget`, `rsync`) and archive (`tar`) analyzers.

use crate::services::ai::types::RiskTag;

use super::super::rules::{Arg, Class};
use super::is_prefix_of;

pub(super) fn curl(prog: &str, args: &[Arg]) -> Class {
    let mut tags = vec![RiskTag::Network];
    let mut rule = "curl";
    let mut i = 0;
    let add = |tags: &mut Vec<RiskTag>, t: RiskTag| {
        if !tags.contains(&t) {
            tags.push(t);
        }
    };
    while i < args.len() {
        let t = args[i].text.as_str();
        i += 1;
        if let Some(long) = t.strip_prefix("--") {
            let (name, value) = match long.split_once('=') {
                Some((n, v)) => (n, Some(v.to_string())),
                None => (long, None),
            };
            let take = |i: &mut usize| {
                value
                    .clone()
                    .or_else(|| args.get(*i).map(|a| a.text.clone()))
            };
            match name {
                "config" => return Class::unknown(prog, "curl --config can hold any option"),
                "request" => {
                    if let Some(m) = take(&mut i)
                        && !matches!(m.to_ascii_uppercase().as_str(), "GET" | "HEAD" | "OPTIONS")
                    {
                        add(&mut tags, RiskTag::ExfilRisk);
                        rule = "curl (sends data)";
                    }
                }
                "output" | "dump-header" | "cookie-jar" | "trace" | "trace-ascii" | "stderr"
                | "libcurl" => {
                    if let Some(v) = take(&mut i)
                        && v != "-"
                        && v != "/dev/null"
                    {
                        add(&mut tags, RiskTag::Write);
                    }
                }
                "remote-name" | "remote-name-all" | "remote-header-name" | "create-dirs" => {
                    add(&mut tags, RiskTag::Write)
                }
                n if n.starts_with("data")
                    || n.starts_with("form")
                    || n == "upload-file"
                    || n == "json"
                    || n == "post301"
                    || n == "post302"
                    || n == "post303" =>
                {
                    add(&mut tags, RiskTag::ExfilRisk);
                    rule = "curl (sends data)";
                }
                _ => {
                    if is_prefix_of(&format!("--{name}"), "--upload-file") {
                        add(&mut tags, RiskTag::ExfilRisk);
                        rule = "curl (sends data)";
                    }
                }
            }
            continue;
        }
        if t.starts_with('-') && t.len() > 1 {
            let chars: Vec<char> = t[1..].chars().collect();
            for (k, ch) in chars.iter().enumerate() {
                let rest: String = chars[k + 1..].iter().collect();
                let value = if rest.is_empty() {
                    args.get(i).map(|a| a.text.clone())
                } else {
                    Some(rest.clone())
                };
                match ch {
                    'K' => return Class::unknown(prog, "curl -K reads options from a file"),
                    'd' | 'F' | 'T' => {
                        add(&mut tags, RiskTag::ExfilRisk);
                        rule = "curl (sends data)";
                        break;
                    }
                    'X' => {
                        if let Some(m) = value
                            && !matches!(
                                m.to_ascii_uppercase().as_str(),
                                "GET" | "HEAD" | "OPTIONS"
                            )
                        {
                            add(&mut tags, RiskTag::ExfilRisk);
                            rule = "curl (sends data)";
                        }
                        break;
                    }
                    'o' | 'D' | 'c' => {
                        if value.is_some_and(|v| v != "-" && v != "/dev/null") {
                            add(&mut tags, RiskTag::Write);
                        }
                        break;
                    }
                    'O' | 'J' => add(&mut tags, RiskTag::Write),
                    // options that take a value we don't need
                    'H' | 'A' | 'e' | 'u' | 'b' | 'm' | 'w' | 'x' | 'y' | 'Y' | 'z' | 'C' | 'E'
                    | 'r' | 't' | 'U' | 'Q' | 'P' => break,
                    _ => {}
                }
            }
        }
    }
    Class::new(rule, &tags)
}

pub(super) fn wget(prog: &str, args: &[Arg]) -> Class {
    let mut tags = vec![RiskTag::Network];
    let mut rule = "wget";
    let mut to_stdout = false;
    let mut spider = false;
    let mut i = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        i += 1;
        if let Some(long) = t.strip_prefix("--") {
            let (name, value) = match long.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (long, None),
            };
            match name {
                "spider" => spider = true,
                "output-document" => {
                    let v = value.or_else(|| args.get(i).map(|a| a.text.as_str()));
                    if v == Some("-") {
                        to_stdout = true;
                    }
                }
                "execute" => return Class::unknown(prog, "wget --execute runs wgetrc commands"),
                "post-data" | "post-file" | "body-data" | "body-file" => {
                    if !tags.contains(&RiskTag::ExfilRisk) {
                        tags.push(RiskTag::ExfilRisk);
                    }
                    rule = "wget (sends data)";
                }
                "method" => {
                    let v = value.or_else(|| args.get(i).map(|a| a.text.as_str()));
                    if v.is_some_and(|m| !matches!(m.to_ascii_uppercase().as_str(), "GET" | "HEAD"))
                    {
                        tags.push(RiskTag::ExfilRisk);
                        rule = "wget (sends data)";
                    }
                }
                _ => {}
            }
            continue;
        }
        if t.starts_with('-') && t.len() > 1 {
            let chars: Vec<char> = t[1..].chars().collect();
            for (k, ch) in chars.iter().enumerate() {
                match ch {
                    'e' => return Class::unknown(prog, "wget -e runs wgetrc commands"),
                    'O' => {
                        let rest: String = chars[k + 1..].iter().collect();
                        let v = if rest.is_empty() {
                            args.get(i).map(|a| a.text.clone())
                        } else {
                            Some(rest)
                        };
                        if v.as_deref() == Some("-") {
                            to_stdout = true;
                        }
                        break;
                    }
                    _ => {}
                }
            }
        }
    }
    if !to_stdout && !spider {
        tags.push(RiskTag::Write);
    }
    Class::new(rule, &tags)
}

pub(super) fn rsync(_prog: &str, args: &[Arg]) -> Class {
    let mut tags = vec![RiskTag::Write];
    let mut rule = "rsync";
    let mut dry = false;
    let mut remote = false;
    for a in args {
        let t = a.text.as_str();
        if t.starts_with("--") {
            let name = t.split('=').next().unwrap_or(t);
            if name == "--dry-run" {
                dry = true;
            } else if name.starts_with("--delete") || name == "--remove-source-files" {
                tags.push(RiskTag::Destructive);
                rule = "rsync --delete";
            } else if name == "--rsh" || name == "--daemon" || name == "--rsync-path" {
                remote = true;
            }
        } else if let Some(shorts) = t.strip_prefix('-') {
            if shorts.contains('n') {
                dry = true;
            }
            if shorts.contains('e') {
                remote = true;
            }
        } else if t.starts_with("rsync://")
            || (t.contains(':')
                && !t.starts_with('/')
                && !t.starts_with("./")
                && !t.starts_with('.'))
        {
            remote = true;
        }
    }
    if dry {
        tags.retain(|t| *t != RiskTag::Write && *t != RiskTag::Destructive);
        tags.push(RiskTag::Read);
    }
    if remote {
        tags.push(RiskTag::Network);
        tags.push(RiskTag::ExfilRisk);
    }
    Class::new(rule, &tags)
}

pub(super) fn tar(prog: &str, args: &[Arg]) -> Class {
    let mut write_mode = false;
    let mut read_mode = false;
    fn letters(s: &str, write_mode: &mut bool, read_mode: &mut bool) {
        for ch in s.chars() {
            match ch {
                'c' | 'r' | 'u' | 'x' | 'A' => *write_mode = true,
                't' | 'd' => *read_mode = true,
                _ => {}
            }
        }
    }
    const DANGEROUS_TAR_LONG: &[&str] = &[
        "to-command",
        "checkpoint-action",
        "use-compress-program",
        "rsh-command",
        "info-script",
        "new-volume-script",
        "index-file",
        "transform-no",
    ];
    for (idx, a) in args.iter().enumerate() {
        let t = a.text.as_str();
        if let Some(long) = t.strip_prefix("--") {
            let name = long.split('=').next().unwrap_or(long);
            if name.len() >= 3
                && DANGEROUS_TAR_LONG
                    .iter()
                    .any(|d| d.starts_with(name) || name == *d)
            {
                return Class::unknown(
                    prog,
                    format!("tar --{name} runs a program or writes output"),
                );
            }
            match name {
                "create" | "append" | "update" | "extract" | "get" | "delete" | "concatenate"
                | "catenate" => write_mode = true,
                "list" | "diff" | "compare" => read_mode = true,
                _ => {}
            }
        } else if t.starts_with('-') && t.len() > 1 {
            if t[1..].contains(['I', 'F']) {
                return Class::unknown(prog, "tar -I/-F runs a program");
            }
            letters(&t[1..], &mut write_mode, &mut read_mode);
        } else if idx == 0 && !t.contains('=') && t.chars().all(|c| c.is_ascii_alphabetic()) {
            // old style: `tar xzf file`
            if t.contains(['I', 'F']) {
                return Class::unknown(prog, "tar I/F runs a program");
            }
            letters(t, &mut write_mode, &mut read_mode);
        }
    }
    if write_mode {
        Class::new("tar (create/extract)", &[RiskTag::Write])
    } else if read_mode {
        Class::new("tar (list/diff)", &[RiskTag::Read])
    } else {
        Class::unknown(prog, "tar: mode not recognized")
    }
}

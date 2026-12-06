use crate::services::ai::types::RiskTag;

use super::super::rules::{Arg, Class};
use super::is_prefix_of;

pub(super) fn sed(prog: &str, args: &[Arg]) -> Class {
    let mut scripts: Vec<&Arg> = Vec::new();
    let mut script_flag = false;
    let mut after_dd = false;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let t = a.text.as_str();
        i += 1;
        if after_dd || !t.starts_with('-') || t == "-" {
            if !script_flag && scripts.is_empty() {
                scripts.push(a);
            } else if a.flaggy && !after_dd {
                return Class::unknown(
                    prog,
                    "sed: an argument is only known at run time and could be -i",
                );
            }
            continue;
        }
        if t == "--" {
            after_dd = true;
            continue;
        }
        if let Some(long) = t.strip_prefix("--") {
            let (name, value) = match long.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (long, None),
            };
            let full = format!("--{name}");
            if is_prefix_of(&full, "--in-place") {
                return Class::new("sed -i", &[RiskTag::Write]);
            }
            if is_prefix_of(&full, "--expression") {
                script_flag = true;
                match value {
                    Some(_) => scripts.push(a),
                    None => {
                        if let Some(next) = args.get(i) {
                            scripts.push(next);
                            i += 1;
                        } else {
                            return Class::unknown(prog, "sed: missing script");
                        }
                    }
                }
                continue;
            }
            if matches!(
                full.as_str(),
                "--quiet"
                    | "--silent"
                    | "--regexp-extended"
                    | "--posix"
                    | "--debug"
                    | "--sandbox"
                    | "--follow-symlinks"
                    | "--null-data"
                    | "--separate"
                    | "--unbuffered"
                    | "--binary"
                    | "--version"
                    | "--help"
                    | "--zero-terminated"
            ) {
                continue;
            }
            return Class::unknown(prog, format!("sed: option {full} not analyzed"));
        }
        // short cluster
        let chars: Vec<char> = t[1..].chars().collect();
        for (k, ch) in chars.iter().enumerate() {
            match ch {
                'i' => return Class::new("sed -i", &[RiskTag::Write]),
                'e' => {
                    script_flag = true;
                    if k + 1 < chars.len() {
                        scripts.push(a);
                    } else if let Some(next) = args.get(i) {
                        scripts.push(next);
                        i += 1;
                    } else {
                        return Class::unknown(prog, "sed: missing script");
                    }
                    break;
                }
                'n' | 's' | 'E' | 'r' | 'u' | 'z' | 'b' => {}
                _ => return Class::unknown(prog, format!("sed: option -{ch} not analyzed")),
            }
        }
    }
    if scripts.is_empty() {
        return Class::unknown(prog, "sed: no script found");
    }
    for s in scripts {
        if s.dynamic {
            return Class::unknown(prog, "sed: script is only known at run time");
        }
        // `-e` attached to a cluster (`-es/a/b/`): the script is the rest of the cluster.
        let text = if s.text.starts_with('-') && !s.text.starts_with("--") {
            match s.text[1..].find('e') {
                Some(p) => &s.text[p + 2..],
                None => s.text.as_str(),
            }
        } else if let Some(v) = s.text.strip_prefix("--expression=") {
            v
        } else {
            s.text.as_str()
        };
        if let Some(why) = sed_script_risk(text) {
            return Class::unknown(prog, format!("sed script {why}"));
        }
    }
    Class::new("sed (no -i)", &[RiskTag::Read])
}

/// Walks a sed script and reports commands that run programs or write files.
fn sed_script_risk(script: &str) -> Option<&'static str> {
    let c: Vec<char> = script.chars().collect();
    let n = c.len();
    let mut i = 0;
    let skip_to_eol = |i: &mut usize| {
        while *i < n && c[*i] != '\n' {
            *i += 1;
        }
    };
    let skip_delimited = |i: &mut usize, delim: char, track_brackets: bool| -> bool {
        let mut in_class = false;
        let mut class_start = 0usize;
        while *i < n {
            if c[*i] == '\\' {
                *i += 2;
                continue;
            }
            if track_brackets {
                if !in_class && c[*i] == '[' {
                    in_class = true;
                    class_start = *i;
                    *i += 1;
                    continue;
                }
                if in_class {
                    // `]` immediately after `[` or `[^` is a literal char in POSIX BRE.
                    let is_first = *i == class_start + 1
                        || (*i == class_start + 2 && c.get(class_start + 1) == Some(&'^'));
                    if c[*i] == ']' && !is_first {
                        in_class = false;
                    }
                    *i += 1;
                    continue;
                }
            }
            if c[*i] == delim {
                *i += 1;
                return true;
            }
            *i += 1;
        }
        false
    };
    while i < n {
        while i < n && (c[i].is_whitespace() || c[i] == ';') {
            i += 1;
        }
        if i >= n {
            break;
        }
        // addresses
        loop {
            if i < n && c[i].is_ascii_digit() {
                while i < n && c[i].is_ascii_digit() {
                    i += 1;
                }
                if i < n && c[i] == '~' {
                    i += 1;
                    while i < n && c[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            } else if i < n && c[i] == '$' {
                i += 1;
            } else if i < n && (c[i] == '/' || c[i] == '\\') {
                let delim = if c[i] == '\\' {
                    i += 1;
                    *c.get(i)?
                } else {
                    '/'
                };
                i += 1;
                if !skip_delimited(&mut i, delim, true) {
                    return Some("has an unterminated address");
                }
                while i < n && matches!(c[i], 'I' | 'M') {
                    i += 1;
                }
            } else if i < n && matches!(c[i], '+' | '~') {
                i += 1;
                while i < n && c[i].is_ascii_digit() {
                    i += 1;
                }
            } else {
                break;
            }
            while i < n && c[i] == ' ' {
                i += 1;
            }
            if i < n && c[i] == ',' {
                i += 1;
                while i < n && c[i] == ' ' {
                    i += 1;
                }
                continue;
            }
            break;
        }
        while i < n && (c[i] == ' ' || c[i] == '!') {
            i += 1;
        }
        if i >= n {
            break;
        }
        let cmd = c[i];
        i += 1;
        match cmd {
            '{' | '}' | 'p' | 'd' | 'D' | 'g' | 'G' | 'h' | 'H' | 'n' | 'N' | 'x' | '=' | 'z'
            | 'P' | 'F' => {}
            's' => {
                let delim = *c.get(i)?;
                i += 1;
                if !skip_delimited(&mut i, delim, true) || !skip_delimited(&mut i, delim, false) {
                    return Some("has an unterminated s command");
                }
                while i < n && !matches!(c[i], ';' | '\n' | '}' | ' ') {
                    if matches!(c[i], 'e' | 'w') {
                        return Some("runs a command or writes a file (s///e or s///w)");
                    }
                    if !matches!(c[i], 'g' | 'p' | 'i' | 'I' | 'm' | 'M' | '0'..='9') {
                        return Some("uses an unrecognized s/// flag");
                    }
                    i += 1;
                }
            }
            'y' => {
                let delim = *c.get(i)?;
                i += 1;
                if !skip_delimited(&mut i, delim, false) || !skip_delimited(&mut i, delim, false) {
                    return Some("has an unterminated y command");
                }
            }
            'e' => return Some("runs a command (e)"),
            'w' | 'W' => return Some("writes a file (w)"),
            'r' | 'R' => return Some("reads a file (r/R)"),
            'a' | 'i' | 'c' => loop {
                skip_to_eol(&mut i);
                if i > 0 && c.get(i.wrapping_sub(1)) == Some(&'\\') && i < n {
                    i += 1;
                } else {
                    break;
                }
            },
            ':' | 'b' | 't' | 'T' => {
                while i < n && !matches!(c[i], ';' | '\n' | '}') {
                    i += 1;
                }
            }
            'q' | 'Q' | 'l' | 'L' => {
                while i < n && c[i].is_ascii_digit() {
                    i += 1;
                }
            }
            '#' => skip_to_eol(&mut i),
            _ => return Some("uses a command that isn't analyzed"),
        }
    }
    None
}

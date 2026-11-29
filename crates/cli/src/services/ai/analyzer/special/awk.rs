use crate::services::ai::types::RiskTag;

use super::super::rules::{Arg, Class};
use super::is_prefix_of;

pub(super) fn awk(prog: &str, args: &[Arg]) -> Class {
    let mut program: Option<&Arg> = None;
    let mut i = 0;
    let mut after_dd = false;
    while i < args.len() {
        let a = &args[i];
        let t = a.text.as_str();
        i += 1;
        if after_dd || !t.starts_with('-') || t == "-" {
            if program.is_none() {
                program = Some(a);
            } else if a.flaggy && !after_dd {
                return Class::unknown(prog, "awk: an argument is only known at run time");
            }
            continue;
        }
        if t == "--" {
            after_dd = true;
            continue;
        }
        if t.starts_with("--") {
            let name = t.split('=').next().unwrap_or(t);
            if matches!(
                name,
                "--version"
                    | "--help"
                    | "--posix"
                    | "--traditional"
                    | "--re-interval"
                    | "--characters-as-bytes"
                    | "--use-lc-numeric"
                    | "--lint"
                    | "--csv"
            ) {
                continue;
            }
            if is_prefix_of(name, "--field-separator") || is_prefix_of(name, "--assign") {
                if !t.contains('=') {
                    i += 1;
                }
                continue;
            }
            return Class::unknown(prog, format!("awk: option {name} not analyzed"));
        }
        for (k, ch) in t[1..].chars().enumerate() {
            match ch {
                'F' | 'v' => {
                    if k + 1 >= t.len() - 1 {
                        i += 1;
                    }
                    break;
                }
                'b' | 'c' | 'n' | 'N' | 'P' | 'r' | 's' | 'S' | 't' | 'u' | 'V' | 'h' => {}
                _ => return Class::unknown(prog, format!("awk: option -{ch} not analyzed")),
            }
        }
    }
    let Some(p) = program else {
        return Class::unknown(prog, "awk: no program found");
    };
    if p.dynamic {
        return Class::unknown(prog, "awk: program is only known at run time");
    }
    if let Some(why) = awk_program_risk(&p.text) {
        return Class::unknown(prog, format!("awk program {why}"));
    }
    Class::new("awk (no system/pipe/redirect)", &[RiskTag::Read])
}

/// Replaces strings, regex literals and comments so only code remains.
fn awk_code_only(src: &str) -> String {
    let c: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            '"' => {
                i += 1;
                while i < c.len() && c[i] != '"' {
                    if c[i] == '\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i += 1;
                out.push_str("\"\"");
            }
            '#' => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            }
            '/' => {
                let prev = out.chars().rev().find(|ch| !ch.is_whitespace());
                let regex = match prev {
                    None => true,
                    Some(p) => "(,;{}!~&|=<>?:+-*%^".contains(p),
                };
                if regex {
                    i += 1;
                    while i < c.len() && c[i] != '/' && c[i] != '\n' {
                        if c[i] == '\\' {
                            i += 1;
                        }
                        i += 1;
                    }
                    i += 1;
                    out.push_str("//");
                } else {
                    out.push('/');
                    i += 1;
                }
            }
            ch => {
                out.push(ch);
                i += 1;
            }
        }
    }
    out
}

fn awk_program_risk(src: &str) -> Option<&'static str> {
    let code = awk_code_only(src);
    if code.contains('@') {
        return Some("uses a gawk directive (@include/@load)");
    }
    for word in code.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        if word == "system" {
            return Some("calls system()");
        }
    }
    let flat = code.replace("||", "  ");
    if flat.contains('|') {
        return Some("pipes to or from a command");
    }
    // `print ... > file` (outside parentheses) writes a file.
    let chars: Vec<char> = code.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let rest: String = chars[i..].iter().collect();
        let word_start = i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_');
        let kw = if word_start && rest.starts_with("printf") {
            6
        } else if word_start && rest.starts_with("print") {
            5
        } else {
            0
        };
        if kw > 0
            && !chars
                .get(i + kw)
                .is_some_and(|c| c.is_alphanumeric() || *c == '_')
        {
            let mut depth = 0i32;
            let mut j = i + kw;
            while j < chars.len() {
                match chars[j] {
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    ';' | '}' | '\n' if depth <= 0 => break,
                    '>' if depth <= 0 => return Some("redirects print output to a file"),
                    _ => {}
                }
                j += 1;
            }
            i = j;
        } else {
            i += 1;
        }
    }
    None
}

use crate::services::ai::types::RiskTag;

use super::super::rules::{Arg, Class};

/// Predicates that take one value; a dynamic value there can't be an option.
const FIND_VALUE_PREDICATES: &[&str] = &[
    "-name",
    "-iname",
    "-path",
    "-ipath",
    "-wholename",
    "-iwholename",
    "-regex",
    "-iregex",
    "-lname",
    "-ilname",
    "-type",
    "-xtype",
    "-user",
    "-group",
    "-uid",
    "-gid",
    "-perm",
    "-size",
    "-mtime",
    "-atime",
    "-ctime",
    "-mmin",
    "-amin",
    "-cmin",
    "-newer",
    "-anewer",
    "-cnewer",
    "-maxdepth",
    "-mindepth",
    "-samefile",
    "-inum",
    "-links",
    "-fstype",
    "-context",
    "-printf",
    "-used",
    "-regextype",
    "-newerat",
    "-newerbt",
    "-newerct",
    "-newermt",
    "-newerac",
    "-newerma",
    "-newermm",
    "-newermc",
    "-newerm",
    "-neweraa",
    "-newerab",
];

const FIND_EXEC: &[&str] = &["-exec", "-execdir", "-ok", "-okdir"];

pub(super) fn find(prog: &str, args: &[Arg]) -> Class {
    let mut tags = vec![RiskTag::Read];
    let mut rule = "find";
    let mut in_paths = true;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let t = a.text.as_str();
        if in_paths && (t.starts_with('-') || t == "(" || t == "!") {
            in_paths = false;
        }
        if in_paths {
            i += 1;
            continue;
        }
        if FIND_EXEC.contains(&t) {
            // The command is analyzed on its own; skip to the terminator.
            while i < args.len() && args[i].text != ";" && args[i].text != "+" {
                i += 1;
            }
            i += 1;
            continue;
        }
        match t {
            "-delete" => {
                tags.push(RiskTag::Destructive);
                rule = "find -delete";
            }
            "-fprint" | "-fprint0" | "-fprintf" | "-fls" => {
                tags.push(RiskTag::Write);
                rule = "find -fprint";
                i += 2;
                continue;
            }
            _ => {}
        }
        if FIND_VALUE_PREDICATES.contains(&t) {
            i += 2;
            continue;
        }
        if a.flaggy {
            return Class::unknown(
                prog,
                "find: an argument is only known at run time and could be -delete or -exec",
            );
        }
        i += 1;
    }
    Class::new(rule, &tags)
}

/// Commands run by `find -exec/-execdir/-ok/-okdir`, with `{}` as a placeholder.
pub fn find_exec_commands(args: &[Arg]) -> Result<Vec<(String, Vec<Arg>)>, String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        if FIND_EXEC.contains(&t) {
            let opt = t.to_string();
            let mut inner = Vec::new();
            i += 1;
            let mut closed = false;
            while i < args.len() {
                let w = &args[i];
                if w.text == ";" || w.text == "+" {
                    closed = true;
                    break;
                }
                // find substitutes whole paths (`./name`), so `{}` can't turn into an option.
                if w.text == "{}" {
                    inner.push(Arg {
                        text: w.text.clone(),
                        dynamic: true,
                        flaggy: false,
                        glob: false,
                    });
                } else {
                    inner.push(w.clone());
                }
                i += 1;
            }
            if !closed {
                return Err(format!("find {opt} without a terminating ';' or '+'"));
            }
            if inner.is_empty() {
                return Err(format!("find {opt} without a command"));
            }
            out.push((opt, inner));
        }
        i += 1;
    }
    Ok(out)
}

/// Returns `true` when `cmd` appears to launch an interactive TUI, pager,
/// remote shell, follow-stream, or password prompt that is likely to wait for
/// human input.
pub fn is_likely_interactive_command(cmd: &str) -> bool {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return false;
    }
    split_shell_segments(trimmed)
        .into_iter()
        .any(segment_is_interactive)
}

fn split_shell_segments(cmd: &str) -> Vec<&str> {
    let mut segments = Vec::new();
    let mut start = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let bytes = cmd.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        if b == b'\\' && !in_single {
            escaped = true;
            i += 1;
            continue;
        }
        if b == b'\'' && !in_double {
            in_single = !in_single;
            i += 1;
            continue;
        }
        if b == b'"' && !in_single {
            in_double = !in_double;
            i += 1;
            continue;
        }
        if !in_single && !in_double {
            if b == b';' {
                segments.push(&cmd[start..i]);
                start = i + 1;
                i += 1;
                continue;
            }
            if b == b'|' {
                segments.push(&cmd[start..i]);
                if i + 1 < bytes.len() && bytes[i + 1] == b'|' {
                    i += 2;
                } else {
                    i += 1;
                }
                start = i;
                continue;
            }
            if b == b'&' && i + 1 < bytes.len() && bytes[i + 1] == b'&' {
                segments.push(&cmd[start..i]);
                i += 2;
                start = i;
                continue;
            }
        }
        i += 1;
    }
    if start < cmd.len() {
        segments.push(&cmd[start..]);
    }
    segments
}

fn tokenize_shell_words(segment: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut in_word = false;
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;

    for ch in segment.chars() {
        if escaped {
            current.push(ch);
            in_word = true;
            escaped = false;
            continue;
        }
        if ch == '\\' && !in_single {
            escaped = true;
            in_word = true;
            continue;
        }
        if ch == '\'' && !in_double {
            in_single = !in_single;
            in_word = true;
            continue;
        }
        if ch == '"' && !in_single {
            in_double = !in_double;
            in_word = true;
            continue;
        }
        if ch.is_whitespace() && !in_single && !in_double {
            if in_word {
                words.push(std::mem::take(&mut current));
                in_word = false;
            }
            continue;
        }
        current.push(ch);
        in_word = true;
    }
    if in_word {
        words.push(current);
    }
    words
}

fn is_env_assignment(word: &str) -> bool {
    let Some((name, _value)) = word.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn command_basename(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

fn has_short_flag(args: &[String], flag: char) -> bool {
    for arg in args {
        if arg == "--" {
            break;
        }
        if arg.starts_with('-')
            && !arg.starts_with("--")
            && arg.len() > 1
            && arg[1..].contains(flag)
        {
            return true;
        }
    }
    false
}

fn segment_is_interactive(segment: &str) -> bool {
    let words = tokenize_shell_words(segment);
    let mut idx = 0;
    while idx < words.len() && is_env_assignment(&words[idx]) {
        idx += 1;
    }
    if idx >= words.len() {
        return false;
    }
    let prog = command_basename(&words[idx]);
    let args = &words[idx + 1..];

    match prog {
        "vim" | "vi" | "nvim" | "nano" | "emacs" | "less" | "more" | "man" | "top" | "htop"
        | "btop" | "passwd" | "su" | "ssh" | "scp" | "sftp" | "tmux" | "screen" | "watch" => true,
        "sudo" => {
            let mut non_interactive = false;
            let mut i = 0;
            while i < args.len() {
                let a = args[i].as_str();
                if a == "--" {
                    i += 1;
                    break;
                }
                if a == "--non-interactive"
                    || (a.starts_with('-') && !a.starts_with("--") && a[1..].contains('n'))
                {
                    non_interactive = true;
                    i += 1;
                } else if matches!(
                    a,
                    "-u" | "-g" | "-h" | "-p" | "-C" | "-T" | "-D" | "-r" | "-t"
                ) {
                    i += 2;
                } else if a.starts_with('-') {
                    i += 1;
                } else {
                    break;
                }
            }
            if !non_interactive {
                return true;
            }
            if i < args.len() {
                let inner_prog = command_basename(&args[i]);
                let inner_args = &args[i + 1..];
                return command_args_interactive(inner_prog, inner_args);
            }
            false
        }
        _ => command_args_interactive(prog, args),
    }
}

fn command_args_interactive(prog: &str, args: &[String]) -> bool {
    match prog {
        "vim" | "vi" | "nvim" | "nano" | "emacs" | "less" | "more" | "man" | "top" | "htop"
        | "btop" | "passwd" | "su" | "ssh" | "scp" | "sftp" | "tmux" | "screen" | "watch" => true,
        "tail" => args.iter().take_while(|a| a.as_str() != "--").any(|a| {
            a == "--follow"
                || a.starts_with("--follow=")
                || (a.starts_with('-')
                    && !a.starts_with("--")
                    && (a[1..].contains('f') || a[1..].contains('F')))
        }),
        "journalctl" => args.iter().take_while(|a| a.as_str() != "--").any(|a| {
            a == "--follow" || (a.starts_with('-') && !a.starts_with("--") && a[1..].contains('f'))
        }),
        "docker" | "podman" => {
            let Some(sub) = args.first() else {
                return false;
            };
            if sub != "exec" {
                return false;
            }
            let rest = &args[1..];
            let has_i = has_short_flag(rest, 'i')
                || rest
                    .iter()
                    .take_while(|a| a.as_str() != "--")
                    .any(|a| a == "--interactive");
            let has_t = has_short_flag(rest, 't')
                || rest
                    .iter()
                    .take_while(|a| a.as_str() != "--")
                    .any(|a| a == "--tty");
            has_i && has_t
        }
        "kubectl" => {
            let Some(sub) = args.first() else {
                return false;
            };
            if sub != "exec" {
                return false;
            }
            let rest = &args[1..];
            let has_i = has_short_flag(rest, 'i')
                || rest
                    .iter()
                    .take_while(|a| a.as_str() != "--")
                    .any(|a| a == "--stdin");
            let has_t = has_short_flag(rest, 't')
                || rest
                    .iter()
                    .take_while(|a| a.as_str() != "--")
                    .any(|a| a == "--tty");
            has_i && has_t
        }
        "git" => {
            let Some(sub) = args.first() else {
                return false;
            };
            let rest = &args[1..];
            match sub.as_str() {
                "rebase" => {
                    has_short_flag(rest, 'i')
                        || rest
                            .iter()
                            .take_while(|a| a.as_str() != "--")
                            .any(|a| a == "--interactive")
                }
                "commit" => {
                    let has_non_interactive_msg =
                        rest.iter().take_while(|a| a.as_str() != "--").any(|a| {
                            a == "-m"
                                || a == "--message"
                                || a.starts_with("--message=")
                                || a == "-F"
                                || a == "--file"
                                || a.starts_with("--file=")
                                || a == "-C"
                                || a == "--reuse-message"
                                || a.starts_with("--reuse-message=")
                                || a == "--no-edit"
                                || a.starts_with("--fixup")
                                || a.starts_with("--squash")
                                || (a.starts_with('-')
                                    && !a.starts_with("--")
                                    && a[1..].contains('m'))
                        });
                    !has_non_interactive_msg
                }
                _ => false,
            }
        }
        _ => false,
    }
}

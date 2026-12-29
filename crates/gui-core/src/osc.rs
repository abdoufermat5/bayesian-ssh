use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const MAX_OUTPUT_TAIL_BYTES: usize = 8 * 1024;
const MAX_STORED_BLOCKS: usize = 256;
const MAX_OSC_BUFFER_BYTES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ShellRunState {
    #[default]
    Idle,
    Prompt,
    Running,
    WaitingInput,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ProgressState {
    #[default]
    Hidden,
    Normal,
    Error,
    Indeterminate,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct OscProgress {
    pub state: ProgressState,
    pub percent: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandBlock {
    pub id: Uuid,
    pub command: String,
    pub cwd: Option<String>,
    pub exit_code: Option<i32>,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub output_tail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OscEvent {
    CwdChanged(String),
    ProgressChanged(OscProgress),
    CommandStarted(String),
    CommandFinished(CommandBlock),
    ImageProtocolDetected(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParserState {
    Ground,
    Esc,
    Osc,
    OscEsc,
    Apc,
    Dcs,
    IgnoreEsc,
}

/// Stateful parser for OSC 7 (CWD), OSC 9;4 (progress), OSC 133 / OSC 633 (semantic shell
/// integration), plus Kitty Graphics (`ESC _ G`) and Sixel (`ESC P q`) detection.
#[derive(Debug)]
pub struct OscTracker {
    state: ParserState,
    osc_buf: Vec<u8>,
    prefix_buf: Vec<u8>,
    cwd: Option<String>,
    progress: OscProgress,
    shell_state: ShellRunState,
    blocks: Vec<CommandBlock>,
    capturing_cmd: bool,
    pending_cmd: String,
    active_block: Option<CommandBlock>,
}

impl Default for OscTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl OscTracker {
    pub fn new() -> Self {
        Self {
            state: ParserState::Ground,
            osc_buf: Vec::new(),
            prefix_buf: Vec::new(),
            cwd: None,
            progress: OscProgress::default(),
            shell_state: ShellRunState::Idle,
            blocks: Vec::new(),
            capturing_cmd: false,
            pending_cmd: String::new(),
            active_block: None,
        }
    }

    pub fn cwd(&self) -> Option<&str> {
        self.cwd.as_deref()
    }

    pub fn progress(&self) -> &OscProgress {
        &self.progress
    }

    pub fn shell_state(&self) -> ShellRunState {
        self.shell_state
    }

    pub fn active_command(&self) -> Option<&str> {
        self.active_block
            .as_ref()
            .map(|b| b.command.as_str())
            .filter(|cmd| !cmd.is_empty())
    }

    pub fn blocks(&self) -> &[CommandBlock] {
        &self.blocks
    }

    pub fn last_error_block(&self) -> Option<&CommandBlock> {
        self.blocks
            .iter()
            .rev()
            .find(|b| b.exit_code.is_some_and(|code| code != 0))
    }

    pub fn feed_bytes(&mut self, bytes: &[u8]) -> Vec<OscEvent> {
        let mut events = Vec::new();
        for &byte in bytes {
            match self.state {
                ParserState::Ground => {
                    if byte == 0x1B {
                        self.state = ParserState::Esc;
                    } else {
                        self.record_visible_byte(byte);
                    }
                }
                ParserState::Esc => match byte {
                    b']' => {
                        self.osc_buf.clear();
                        self.state = ParserState::Osc;
                    }
                    b'_' => {
                        self.prefix_buf.clear();
                        self.state = ParserState::Apc;
                    }
                    b'P' => {
                        self.prefix_buf.clear();
                        self.state = ParserState::Dcs;
                    }
                    b'\\' => {
                        self.state = ParserState::Ground;
                    }
                    _ => {
                        self.state = ParserState::Ground;
                    }
                },
                ParserState::Osc => match byte {
                    0x07 => {
                        self.handle_osc(&mut events);
                        self.state = ParserState::Ground;
                    }
                    0x1B => {
                        self.state = ParserState::OscEsc;
                    }
                    _ => {
                        if self.osc_buf.len() < MAX_OSC_BUFFER_BYTES {
                            self.osc_buf.push(byte);
                        }
                    }
                },
                ParserState::OscEsc => {
                    if byte == b'\\' {
                        self.handle_osc(&mut events);
                        self.state = ParserState::Ground;
                    } else {
                        if self.osc_buf.len() < MAX_OSC_BUFFER_BYTES {
                            self.osc_buf.push(0x1B);
                            self.osc_buf.push(byte);
                        }
                        self.state = ParserState::Osc;
                    }
                }
                ParserState::Apc => {
                    if self.prefix_buf.is_empty() && byte == b'G' {
                        events.push(OscEvent::ImageProtocolDetected("kitty".to_string()));
                        self.prefix_buf.push(byte);
                    }
                    match byte {
                        0x07 => self.state = ParserState::Ground,
                        0x1B => self.state = ParserState::IgnoreEsc,
                        _ => {}
                    }
                }
                ParserState::Dcs => {
                    if self.prefix_buf.is_empty() && byte == b'q' {
                        events.push(OscEvent::ImageProtocolDetected("sixel".to_string()));
                        self.prefix_buf.push(byte);
                    } else if self.prefix_buf.is_empty() && (byte.is_ascii_digit() || byte == b';')
                    {
                        // Sixel parameters may precede `q`, e.g. ESC P 0;1 q ...
                    } else if self.prefix_buf.is_empty() && byte != 0x1B && byte != 0x07 {
                        self.prefix_buf.push(byte);
                    }
                    match byte {
                        0x07 => self.state = ParserState::Ground,
                        0x1B => self.state = ParserState::IgnoreEsc,
                        _ => {}
                    }
                }
                ParserState::IgnoreEsc => {
                    self.state = ParserState::Ground;
                }
            }
        }
        events
    }

    fn record_visible_byte(&mut self, byte: u8) {
        if byte == 0x0D {
            return;
        }
        let ch = if byte == b'\n' || byte == b'\t' || (0x20..0x7F).contains(&byte) {
            byte as char
        } else {
            return;
        };

        if self.capturing_cmd {
            if byte != b'\n' && self.pending_cmd.len() < 1024 {
                self.pending_cmd.push(ch);
            }
        } else if let Some(block) = self.active_block.as_mut() {
            block.output_tail.push(ch);
            if block.output_tail.len() > MAX_OUTPUT_TAIL_BYTES {
                let mut drop_idx = block.output_tail.len() - MAX_OUTPUT_TAIL_BYTES;
                while !block.output_tail.is_char_boundary(drop_idx) {
                    drop_idx += 1;
                }
                block.output_tail.drain(..drop_idx);
            }
        }
    }

    fn handle_osc(&mut self, events: &mut Vec<OscEvent>) {
        let raw = String::from_utf8_lossy(&self.osc_buf).into_owned();
        self.osc_buf.clear();

        if let Some(rest) = raw.strip_prefix("7;") {
            if let Some(path) = parse_osc7_cwd(rest) {
                self.cwd = Some(path.clone());
                events.push(OscEvent::CwdChanged(path));
            }
        } else if let Some(rest) = raw.strip_prefix("9;4;") {
            if let Some(progress) = parse_osc9_progress(rest) {
                self.progress = progress;
                events.push(OscEvent::ProgressChanged(progress));
            }
        } else if let Some(rest) = raw.strip_prefix("133;") {
            self.handle_osc133(rest, events);
        } else if let Some(rest) = raw.strip_prefix("633;") {
            self.handle_osc633(rest, events);
        }
    }

    fn handle_osc633(&mut self, payload: &str, events: &mut Vec<OscEvent>) {
        if let Some(rest) = payload.strip_prefix("E;") {
            // VS Code shell integration format: `633;E;<commandline>[;<nonce>]`
            let raw_cmd = rest.split(';').next().unwrap_or_default();
            let decoded = unescape_osc633(raw_cmd);
            self.capturing_cmd = false;
            self.pending_cmd = decoded;
            return;
        }
        if let Some(rest) = payload.strip_prefix("P;") {
            if let Some(raw_cwd) = rest.strip_prefix("Cwd=") {
                let decoded = unescape_osc633(raw_cwd.trim());
                if !decoded.is_empty() {
                    self.cwd = Some(decoded.clone());
                    events.push(OscEvent::CwdChanged(decoded));
                }
            }
            return;
        }
        self.handle_osc133(payload, events);
    }

    fn handle_osc133(&mut self, payload: &str, events: &mut Vec<OscEvent>) {
        let mut parts = payload.split(';');
        let Some(kind) = parts.next() else {
            return;
        };
        match kind {
            "A" => {
                // Prompt start. Close any lingering capture cleanly.
                self.capturing_cmd = false;
                self.pending_cmd.clear();
                self.shell_state = ShellRunState::Prompt;
            }
            "B" => {
                // Command input start. Optional inline command text supported.
                self.capturing_cmd = true;
                self.pending_cmd.clear();
                self.shell_state = ShellRunState::WaitingInput;
                if let Some(inline_cmd) = parts.next()
                    && !inline_cmd.is_empty()
                {
                    self.pending_cmd = inline_cmd.to_string();
                }
            }
            "C" => {
                // Command executed. Optional inline command text overrides captured text.
                self.capturing_cmd = false;
                let inline_cmd = parts.next().map(str::trim).unwrap_or_default();
                let cmd = if !inline_cmd.is_empty() {
                    inline_cmd.to_string()
                } else {
                    self.pending_cmd.trim().to_string()
                };
                self.pending_cmd.clear();
                self.shell_state = if is_likely_interactive_command(&cmd) {
                    ShellRunState::WaitingInput
                } else {
                    ShellRunState::Running
                };
                let block = CommandBlock {
                    id: Uuid::new_v4(),
                    command: cmd.clone(),
                    cwd: self.cwd.clone(),
                    exit_code: None,
                    started_at: Utc::now(),
                    finished_at: None,
                    output_tail: String::new(),
                };
                self.active_block = Some(block);
                events.push(OscEvent::CommandStarted(cmd));
            }
            "D" => {
                self.capturing_cmd = false;
                self.shell_state = ShellRunState::Idle;
                let exit_code = parts.next().and_then(|s| s.trim().parse::<i32>().ok());
                let mut block = self.active_block.take().unwrap_or_else(|| CommandBlock {
                    id: Uuid::new_v4(),
                    command: self.pending_cmd.trim().to_string(),
                    cwd: self.cwd.clone(),
                    exit_code: None,
                    started_at: Utc::now(),
                    finished_at: None,
                    output_tail: String::new(),
                });
                self.pending_cmd.clear();
                block.exit_code = exit_code;
                block.finished_at = Some(Utc::now());
                block.output_tail = block.output_tail.trim_end().to_string();
                self.blocks.push(block.clone());
                if self.blocks.len() > MAX_STORED_BLOCKS {
                    let excess = self.blocks.len() - MAX_STORED_BLOCKS;
                    self.blocks.drain(..excess);
                }
                events.push(OscEvent::CommandFinished(block));
            }
            _ => {}
        }
    }
}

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
        if arg.starts_with('-') && !arg.starts_with("--") && arg.len() > 1 {
            if arg[1..].contains(flag) {
                return true;
            }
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
                } else if matches!(a, "-u" | "-g" | "-h" | "-p" | "-C" | "-T" | "-D" | "-r" | "-t")
                {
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
        "tail" => {
            args.iter()
                .take_while(|a| a.as_str() != "--")
                .any(|a| {
                    a == "--follow"
                        || a.starts_with("--follow=")
                        || (a.starts_with('-')
                            && !a.starts_with("--")
                            && (a[1..].contains('f') || a[1..].contains('F')))
                })
        }
        "journalctl" => {
            args.iter().take_while(|a| a.as_str() != "--").any(|a| {
                a == "--follow"
                    || (a.starts_with('-') && !a.starts_with("--") && a[1..].contains('f'))
            })
        }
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

fn unescape_osc633(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && bytes[i + 1] == b'x'
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 2]), hex_val(bytes[i + 3]))
        {
            out.push((hi << 4) | lo);
            i += 4;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_osc7_cwd(uri: &str) -> Option<String> {
    let trimmed = uri.trim();
    let without_scheme = trimmed.strip_prefix("file://")?;
    let path_start = without_scheme.find('/')?;
    let raw_path = &without_scheme[path_start..];
    Some(percent_decode(raw_path))
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn parse_osc9_progress(payload: &str) -> Option<OscProgress> {
    let mut parts = payload.split(';');
    let state_code = parts.next()?.trim().parse::<u8>().ok()?;
    let state = match state_code {
        0 => ProgressState::Hidden,
        1 => ProgressState::Normal,
        2 => ProgressState::Error,
        3 => ProgressState::Indeterminate,
        4 => ProgressState::Paused,
        _ => return None,
    };
    let percent = parts
        .next()
        .and_then(|s| s.trim().parse::<u8>().ok())
        .map(|p| p.min(100));
    Some(OscProgress { state, percent })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_osc7_cwd_with_percent_decoding() {
        let mut tracker = OscTracker::new();
        let events = tracker.feed_bytes(b"\x1b]7;file://prod-db-01/var/log/my%20app\x07");
        assert_eq!(
            events,
            vec![OscEvent::CwdChanged("/var/log/my app".to_string())]
        );
        assert_eq!(tracker.cwd(), Some("/var/log/my app"));
    }

    #[test]
    fn parses_osc9_progress_states() {
        let mut tracker = OscTracker::new();
        let ev1 = tracker.feed_bytes(b"\x1b]9;4;1;42\x1b\\");
        assert_eq!(
            ev1,
            vec![OscEvent::ProgressChanged(OscProgress {
                state: ProgressState::Normal,
                percent: Some(42),
            })]
        );
        let ev2 = tracker.feed_bytes(b"\x1b]9;4;2;100\x07");
        assert_eq!(
            ev2,
            vec![OscEvent::ProgressChanged(OscProgress {
                state: ProgressState::Error,
                percent: Some(100),
            })]
        );
        let ev3 = tracker.feed_bytes(b"\x1b]9;4;0\x07");
        assert_eq!(
            ev3,
            vec![OscEvent::ProgressChanged(OscProgress {
                state: ProgressState::Hidden,
                percent: None,
            })]
        );
    }

    #[test]
    fn tracks_osc133_lifecycle_and_error_block() {
        let mut tracker = OscTracker::new();
        tracker.feed_bytes(b"\x1b]7;file://bastion/etc/nginx\x07");
        let events = tracker.feed_bytes(
            b"\x1b]133;A\x07\x1b]133;B\x07nginx -t\x1b]133;C\x07nginx: [emerg] unexpected end of file\n\x1b]133;D;1\x07",
        );
        assert_eq!(events.len(), 2);
        assert!(matches!(&events[0], OscEvent::CommandStarted(cmd) if cmd == "nginx -t"));
        let err = tracker.last_error_block().expect("expected error block");
        assert_eq!(err.command, "nginx -t");
        assert_eq!(err.exit_code, Some(1));
        assert_eq!(err.cwd.as_deref(), Some("/etc/nginx"));
        assert!(err.output_tail.contains("unexpected end of file"));
    }

    #[test]
    fn detects_kitty_and_sixel_protocols() {
        let mut tracker = OscTracker::new();
        let events = tracker.feed_bytes(b"\x1b_Ga=T,f=100;AAAA\x1b\\\x1bP0;1q\"1;1\x1b\\");
        assert_eq!(
            events,
            vec![
                OscEvent::ImageProtocolDetected("kitty".to_string()),
                OscEvent::ImageProtocolDetected("sixel".to_string()),
            ]
        );
    }

    #[test]
    fn tracks_osc133_shell_run_state_transitions() {
        let mut tracker = OscTracker::new();
        assert_eq!(tracker.shell_state(), ShellRunState::Idle);
        assert_eq!(tracker.active_command(), None);

        tracker.feed_bytes(b"\x1b]133;A\x07");
        assert_eq!(tracker.shell_state(), ShellRunState::Prompt);

        tracker.feed_bytes(b"\x1b]133;B\x07");
        assert_eq!(tracker.shell_state(), ShellRunState::WaitingInput);

        tracker.feed_bytes(b"ls -la\x1b]133;C\x07");
        assert_eq!(tracker.shell_state(), ShellRunState::Running);
        assert_eq!(tracker.active_command(), Some("ls -la"));

        tracker.feed_bytes(b"\x1b]133;D;0\x07");
        assert_eq!(tracker.shell_state(), ShellRunState::Idle);
        assert_eq!(tracker.active_command(), None);

        // Interactive command marks shell as waiting for input during C.
        tracker.feed_bytes(b"\x1b]133;A\x07\x1b]133;B\x07\x1b]133;C;vim /etc/hosts\x07");
        assert_eq!(tracker.shell_state(), ShellRunState::WaitingInput);
        assert_eq!(tracker.active_command(), Some("vim /etc/hosts"));

        // Lingering capture is closed by A.
        tracker.feed_bytes(b"\x1b]133;D;0\x07\x1b]133;B\x07partial\x1b]133;A\x07");
        assert_eq!(tracker.shell_state(), ShellRunState::Prompt);
        tracker.feed_bytes(b"\x1b]133;C\x07");
        assert_eq!(tracker.active_command(), None);
    }

    #[test]
    fn parses_osc633_shell_integration_alias() {
        let mut tracker = OscTracker::new();
        let cwd_events = tracker.feed_bytes(b"\x1b]633;P;Cwd=/srv/my\\x20app\x07");
        assert_eq!(
            cwd_events,
            vec![OscEvent::CwdChanged("/srv/my app".to_string())]
        );
        assert_eq!(tracker.cwd(), Some("/srv/my app"));

        tracker.feed_bytes(b"\x1b]633;A\x07");
        assert_eq!(tracker.shell_state(), ShellRunState::Prompt);
        tracker.feed_bytes(b"\x1b]633;B\x07");
        assert_eq!(tracker.shell_state(), ShellRunState::WaitingInput);
        tracker.feed_bytes(b"\x1b]633;E;echo\\x20a\\x3bb;nonce123\x07");
        let start_ev = tracker.feed_bytes(b"\x1b]633;C\x07");
        assert_eq!(
            start_ev,
            vec![OscEvent::CommandStarted("echo a;b".to_string())]
        );
        assert_eq!(tracker.shell_state(), ShellRunState::Running);
        assert_eq!(tracker.active_command(), Some("echo a;b"));

        let finish_ev = tracker.feed_bytes(b"ok\n\x1b]633;D;0\x07");
        assert_eq!(tracker.shell_state(), ShellRunState::Idle);
        assert_eq!(finish_ev.len(), 1);
        assert!(matches!(
            &finish_ev[0],
            OscEvent::CommandFinished(block)
                if block.command == "echo a;b"
                    && block.cwd.as_deref() == Some("/srv/my app")
                    && block.exit_code == Some(0)
        ));
    }

    #[test]
    fn detects_interactive_commands_without_common_false_positives() {
        for cmd in [
            "sudo systemctl restart nginx",
            "su - root",
            "vim /etc/hosts",
            "/usr/bin/vi a.txt",
            "nvim",
            "nano config.toml",
            "emacs",
            "less /var/log/syslog",
            "more file",
            "man ssh",
            "top",
            "htop",
            "btop",
            "passwd",
            "ssh prod-01",
            "scp a b:c",
            "sftp host",
            "tmux attach",
            "screen -r",
            "watch -n 1 ls",
            "tail -f /var/log/syslog",
            "tail -fn 100 /var/log/syslog",
            "journalctl -f",
            "journalctl -fu nginx",
            "docker exec -it app bash",
            "docker exec -i -t app sh",
            "kubectl exec -it pod-0 -- bash",
            "git rebase -i HEAD~3",
            "git commit",
            "git commit -a",
            "git commit --amend",
            "ls | less",
            "cd /etc && sudo -n vim hosts",
        ] {
            assert!(
                is_likely_interactive_command(cmd),
                "expected interactive: {cmd}"
            );
        }

        for cmd in [
            "",
            "ls -la",
            "echo \"sudo vim\"",
            "sudo -n true",
            "sudo -n systemctl status nginx",
            "tail -n 20 /var/log/syslog",
            "journalctl -u nginx -n 50",
            "docker exec app ls",
            "docker exec -i app sh",
            "kubectl exec pod-0 -- ls",
            "git rebase main",
            "git commit -m \"fix: handle ; edge case\"",
            "git commit -am \"quick fix\"",
            "git commit --amend --no-edit",
        ] {
            assert!(
                !is_likely_interactive_command(cmd),
                "expected non-interactive: {cmd}"
            );
        }
    }
}

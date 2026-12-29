use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

mod interactive;
mod parse;
#[cfg(test)]
mod tests;

pub use self::interactive::is_likely_interactive_command;
use self::parse::{parse_osc7_cwd, parse_osc9_progress, unescape_osc633};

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

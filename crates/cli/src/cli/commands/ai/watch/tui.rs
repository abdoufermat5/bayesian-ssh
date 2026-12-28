use super::events::{Pending, Run};
use crate::cli::commands::ai::approve::render_request;
use crate::services::ai::control_client::RunHello;
use crate::services::ai::feed::{
    FeedContext, Folder, RunHeader, event_line, request_lines, run_header,
};
use crate::services::ai::ipc::ClientMsg;
use crate::services::ai::types::{AiEvent, ApprovalOutcome, ApprovalRequest, Tier};
use crate::services::ai::ui::{self, Style, Tone};
use anyhow::Result;
use chrono::Utc;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use tokio::sync::mpsc;

/// Whether the run sits on a terminal, which decides raw endings and the footer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Term {
    Tty,
    Piped,
}

impl Term {
    pub(super) fn is_tty(&self) -> bool {
        matches!(self, Term::Tty)
    }
}

/// Whether the footer is currently on screen.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FooterState {
    Hidden,
    Drawn,
}

/// Keeps the terminal in raw mode; restores it on drop and on panic.
pub(super) struct RawGuard;

impl RawGuard {
    pub(super) fn new() -> Result<Self> {
        crossterm::terminal::enable_raw_mode()?;
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let _ = crossterm::terminal::disable_raw_mode();
            prev(info);
        }));
        Ok(RawGuard)
    }
}

impl Drop for RawGuard {
    fn drop(&mut self) {
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

/// Writes lines, keeping the two-line footer under them on a terminal.
pub(super) struct Out {
    pub(super) term: Term,
    pub(super) footer: FooterState,
}

impl Out {
    fn eol(&self) -> &'static str {
        if self.term.is_tty() { "\r\n" } else { "\n" }
    }

    fn clear_footer(&mut self, w: &mut impl Write) {
        if self.footer == FooterState::Drawn {
            let _ = write!(w, "\r\x1b[2K\x1b[1A\x1b[2K\r");
            self.footer = FooterState::Hidden;
        }
    }

    fn emit(&mut self, lines: &[String], footer: &str) {
        let mut w = std::io::stdout().lock();
        self.clear_footer(&mut w);
        for l in lines {
            let _ = write!(w, "{}{}", l.replace('\n', self.eol()), self.eol());
        }
        if self.term.is_tty() {
            let _ = write!(w, "{footer}");
            self.footer = FooterState::Drawn;
        }
        let _ = w.flush();
    }

    pub(super) fn finish(&mut self) {
        let mut w = std::io::stdout().lock();
        self.clear_footer(&mut w);
        let _ = w.flush();
    }
}

/// `1 agent · 0 waiting` on the left, the keys on the right, under a rule.
pub(super) fn footer_text(style: &Style, width: usize, agents: usize, waiting: usize) -> String {
    let left = format!(
        "{agents} {} {} {waiting} waiting",
        if agents == 1 { "agent" } else { "agents" },
        style.glyph(ui::Glyph::Dot)
    );
    let right = format!(
        "q quit   r reads on/off   {} last request",
        if style.unicode { "⏎" } else { "enter" }
    );
    let fill = width
        .saturating_sub(ui::display_width(&left) + ui::display_width(&right))
        .max(2);
    let rule = if style.unicode { "─" } else { "-" }.repeat(width);
    format!(
        "{}\r\n{left}{}{}",
        style.paint(Tone::Dim, &rule),
        " ".repeat(fill),
        style.paint(Tone::Dim, &right)
    )
}

/// How events are printed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Output {
    /// One JSON event per line; no prompts, no footer.
    Json,
    /// The human feed.
    Human,
}

impl Output {
    pub(super) fn is_json(&self) -> bool {
        matches!(self, Output::Json)
    }
}

/// Whether the next run header needs a blank line above it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HeaderState {
    /// No run header has been printed yet.
    First,
    /// A run header has been printed.
    Printed,
}

/// What `a` and `d` send for the newest waiting request.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Approve,
    Deny,
}

pub(super) struct Watcher {
    pub(super) style: Style,
    pub(super) ctx: FeedContext,
    pub(super) folder: Folder,
    pub(super) out: Out,
    pub(super) output: Output,
    pub(super) term: Term,
    pub(super) host: Option<String>,
    pub(super) runs: HashMap<String, Run>,
    pub(super) pending: Vec<Pending>,
    pub(super) seen_requests: HashSet<String>,
    pub(super) header: HeaderState,
    /// Events shown from the audit log on joining a run, so the same event arriving on
    /// the live stream is not shown twice.
    pub(super) replayed: HashSet<String>,
    /// Runs whose end has been shown.
    pub(super) ended: HashSet<String>,
}

impl Watcher {
    pub(super) fn footer(&self) -> String {
        footer_text(
            &self.style,
            self.ctx.width,
            self.runs.len(),
            self.pending.len(),
        )
    }

    pub(super) fn print(&mut self, lines: &[String]) {
        let footer = self.footer();
        self.out.emit(lines, &footer);
    }

    fn host_ok(&self, ev: &AiEvent) -> bool {
        let Some(want) = &self.host else { return true };
        match ev {
            AiEvent::Call { call, .. } => call.host.as_deref() == Some(want.as_str()),
            AiEvent::Result { call_id, .. } => self.ctx.call_host(call_id) == Some(want.as_str()),
            _ => true,
        }
    }

    /// The terminal may have been resized since the last line: draw to its width now.
    pub(super) fn fit(&mut self) {
        if self.term.is_tty() {
            self.ctx.width = ui::width();
        }
    }

    pub(super) fn joined(&mut self, hello: RunHello, cmd: mpsc::UnboundedSender<ClientMsg>) {
        self.fit();
        self.ctx.note_run(&hello.run_id, &hello.client);
        let header = RunHeader {
            client: hello.client.clone(),
            run_id: hello.run_id.clone(),
            policy: hello.policy.clone(),
            // Servers older than these fields send them empty.
            on_behalf_of: if hello.on_behalf_of.is_empty() {
                whoami::username()
            } else {
                hello.on_behalf_of.clone()
            },
            hosts: hello.hosts.clone(),
            started_at: hello.started_at.clone(),
        };
        self.runs.insert(hello.run_id.clone(), Run { hello, cmd });
        if self.output.is_json() {
            return;
        }
        let mut lines = Vec::new();
        if self.header == HeaderState::First {
            lines.push(String::new());
        }
        self.header = HeaderState::Printed;
        lines.push(run_header(&self.style, &header, self.ctx.width));
        lines.push(String::new());
        self.print(&lines);
    }

    /// Reads whose result never came (the call failed) are shown after a moment anyway.
    pub(super) fn release_held(&mut self, now: chrono::DateTime<Utc>) {
        let held = self.ctx.take_held(now, chrono::Duration::seconds(2));
        let mut out = Vec::new();
        for l in held {
            let line = l.render(&self.style, self.ctx.width);
            out.extend(self.folder.push(&self.style, true, Some(line)));
        }
        if !out.is_empty() {
            self.print(&out);
        }
    }

    pub(super) fn event(&mut self, ev: AiEvent) {
        if let Ok(key) = serde_json::to_string(&ev)
            && self.replayed.remove(&key)
        {
            return;
        }
        self.event_at(ev, Utc::now());
    }

    /// What the run did before `watch` joined it, from the audit log, at its own times.
    pub(super) fn replay(&mut self, events: Vec<(chrono::DateTime<Utc>, AiEvent)>) {
        for (at, ev) in events {
            if let Ok(key) = serde_json::to_string(&ev) {
                self.replayed.insert(key);
            }
            self.event_at(ev, at);
        }
    }

    fn event_at(&mut self, ev: AiEvent, now: chrono::DateTime<Utc>) {
        self.fit();
        if let AiEvent::RunEnded { run_id, .. } = &ev {
            self.ended.insert(run_id.clone());
        }
        let ok = self.host_ok(&ev);
        // Always feed the context, so later lines know their call even when hidden.
        let line = event_line(&self.style, &ev, &mut self.ctx, now);
        if !ok {
            return;
        }
        if self.output.is_json() {
            if let Ok(s) = serde_json::to_string(&ev) {
                println!("{s}");
            }
            return;
        }
        let read = self.ctx.last_was_read();
        let mut lines = self.folder.push(&self.style, read, line);
        if let AiEvent::Approval { request_id, .. } = &ev {
            let had = self.pending.len();
            self.pending.retain(|p| &p.request.request_id != request_id);
            if self.pending.len() != had {
                lines.extend(self.next_card(now));
            }
        }
        if !lines.is_empty() || matches!(ev, AiEvent::Approval { .. }) {
            self.print(&lines);
        }
    }

    /// The card of the newest request still waiting, if any.
    fn next_card(&mut self, now: chrono::DateTime<Utc>) -> Vec<String> {
        let Some(req) = self.pending.last().map(|p| p.request.clone()) else {
            return Vec::new();
        };
        request_lines(&self.style, &req, &mut self.ctx, now, self.term.is_tty())
    }

    pub(super) fn request(&mut self, run_id: String, request: ApprovalRequest) {
        self.fit();
        if !self.seen_requests.insert(request.request_id.clone()) || self.output.is_json() {
            return;
        }
        let now = Utc::now();
        let mut lines: Vec<String> = self.folder.flush(&self.style).into_iter().collect();
        lines.extend(request_lines(
            &self.style,
            &request,
            &mut self.ctx,
            now,
            self.term.is_tty(),
        ));
        self.pending.push(Pending { run_id, request });
        self.print(&lines);
    }

    pub(super) fn note(&mut self, text: &str) {
        let line = format!("          {}", self.style.paint(Tone::Dim, text));
        self.print(&[line]);
    }

    /// Handle a key; `true` quits.
    pub(super) fn key(&mut self, k: KeyEvent) -> bool {
        if k.kind != KeyEventKind::Press {
            return false;
        }
        match k.code {
            KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => return true,
            KeyCode::Char('q') | KeyCode::Esc => return true,
            KeyCode::Char('r') => {
                let folded = self.folder.toggle();
                let mut lines: Vec<String> = self.folder.flush(&self.style).into_iter().collect();
                lines.push(format!(
                    "          {}",
                    self.style.paint(
                        Tone::Dim,
                        if folded {
                            "reads: folded after three"
                        } else {
                            "reads: all shown"
                        }
                    )
                ));
                self.print(&lines);
            }
            KeyCode::Char('a') => self.decide(Verdict::Approve),
            KeyCode::Char('d') => self.decide(Verdict::Deny),
            KeyCode::Enter => match self.pending.last() {
                Some(p) => {
                    let text = match self.runs.get(&p.run_id) {
                        Some(r) => render_request(&r.hello, &p.request),
                        None => "That run has ended.".into(),
                    };
                    let mut lines: Vec<String> = text.lines().map(String::from).collect();
                    lines.push(String::new());
                    lines.push("          a approve    d deny".into());
                    self.print(&lines);
                }
                None => self.note("nothing is waiting for you"),
            },
            _ => {}
        }
        false
    }

    fn decide(&mut self, verdict: Verdict) {
        let Some(p) = self.pending.pop() else {
            self.note("nothing is waiting for you");
            return;
        };
        let who = format!("{}@cli", whoami::username());
        let outcome = match verdict {
            Verdict::Approve => ApprovalOutcome::Approved {
                by: who,
                channel: "cli".into(),
                grant: None,
            },
            Verdict::Deny => ApprovalOutcome::Denied {
                by: who,
                reason: None,
            },
        };
        let sent = self.runs.get(&p.run_id).is_some_and(|r| {
            r.cmd
                .send(ClientMsg::Decide {
                    request_id: p.request.request_id.clone(),
                    outcome,
                })
                .is_ok()
        });
        if !sent {
            self.note("that run has ended; nothing to decide");
        } else if verdict == Verdict::Approve && p.request.tier == Tier::TwoPerson {
            self.note("this request needs a second, different approver");
        }
        // The approval event prints the outcome; show the next card now if more wait.
        let lines = self.next_card(Utc::now());
        if !lines.is_empty() {
            self.print(&lines);
        }
    }

    pub(super) fn gone(&mut self, run_id: &str) {
        // The socket closed without a RunEnded on the stream: say so anyway.
        if self.runs.contains_key(run_id) && !self.ended.contains(run_id) {
            self.event_at(
                AiEvent::RunEnded {
                    run_id: run_id.to_string(),
                    reason: "client disconnected".into(),
                },
                Utc::now(),
            );
        }
        self.runs.remove(run_id);
        self.pending.retain(|p| p.run_id != run_id);
        if !self.output.is_json() {
            self.print(&[]);
        }
    }
}

use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event, EventListener};

/// Side effects emitted by `alacritty_terminal::Term` during `parser.advance`.
///
/// Queued without locking `ManagerInner` so `SessionManager::feed_output` can drain them
/// safely after releasing the manager lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TermSideEffect {
    PtyWrite(String),
    ClipboardWrite(String),
    ClipboardReadRequest,
    Title(String),
    Bell,
}

#[derive(Clone)]
pub(crate) struct SessionEventListener {
    queue: Arc<Mutex<Vec<TermSideEffect>>>,
}

impl SessionEventListener {
    pub(super) fn new(queue: Arc<Mutex<Vec<TermSideEffect>>>) -> Self {
        Self { queue }
    }
}

impl EventListener for SessionEventListener {
    fn send_event(&self, event: Event) {
        let effect = match event {
            Event::PtyWrite(data) => TermSideEffect::PtyWrite(data),
            Event::ClipboardStore(_, text) => TermSideEffect::ClipboardWrite(text),
            Event::ClipboardLoad(_, _) => TermSideEffect::ClipboardReadRequest,
            Event::Title(title) => TermSideEffect::Title(title),
            Event::Bell => TermSideEffect::Bell,
            _ => return,
        };
        let mut guard = self
            .queue
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.push(effect);
    }
}

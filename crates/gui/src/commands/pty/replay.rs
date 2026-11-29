//! Detached-output replay buffer helpers.

use super::output::PtyChunk;
use crate::commands::{MAX_DETACHED_BUFFER_BYTES, PtySession, REPLAY_TRIM_SLACK_BYTES};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use tauri::ipc::Channel;

/// Byte ring buffer for detached PTY replay.
///
/// Output is copied into one `VecDeque<u8>`: no allocation per chunk, and no
/// per-chunk overhead when an interactive session echoes keystroke-sized chunks.
/// Once it passes `MAX_DETACHED_BUFFER_BYTES + REPLAY_TRIM_SLACK_BYTES` the front
/// is trimmed back to `MAX_DETACHED_BUFFER_BYTES`, at a UTF-8 char boundary.
#[derive(Default)]
pub struct ReplayBuffer {
    bytes: VecDeque<u8>,
}

impl ReplayBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    /// Append `data`, trimming the front when over the limit plus slack.
    /// Returns the number of bytes dropped from the front.
    pub fn push(&mut self, data: &str) -> usize {
        self.bytes.extend(data.as_bytes());
        if self.bytes.len() <= MAX_DETACHED_BUFFER_BYTES + REPLAY_TRIM_SLACK_BYTES {
            return 0;
        }
        // Only whole `&str`s go in, so skipping continuation bytes (`10xxxxxx`)
        // lands on the first byte of a character.
        let mut cut = self.bytes.len() - MAX_DETACHED_BUFFER_BYTES;
        while self.bytes.get(cut).is_some_and(|b| b & 0xC0 == 0x80) {
            cut += 1;
        }
        self.bytes.drain(..cut);
        cut
    }

    /// Replace all buffered content with a single snapshot string.
    pub fn replace(&mut self, snapshot: String) {
        self.bytes.clear();
        self.bytes.extend(snapshot.as_bytes());
    }

    /// The buffered output as one contiguous replay string.
    pub fn flatten(&self) -> String {
        let (front, back) = self.bytes.as_slices();
        let mut out = Vec::with_capacity(self.bytes.len());
        out.extend_from_slice(front);
        out.extend_from_slice(back);
        // Valid by construction (see `push`); lossy rather than panicking if not.
        String::from_utf8(out)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
    }
}

pub(super) fn append_to_output_buffer(
    buffer: &Arc<Mutex<ReplayBuffer>>,
    replay_offset: &Arc<Mutex<usize>>,
    data: &str,
) {
    let Ok(mut buffer) = buffer.lock() else {
        return;
    };
    let dropped = buffer.push(data);
    if dropped > 0
        && let Ok(mut offset) = replay_offset.lock()
    {
        *offset = offset.saturating_sub(dropped);
    }
}

pub(super) fn take_full_replay(session: &PtySession) -> String {
    let buffer = session
        .output_buffer
        .lock()
        .map(|b| b.flatten())
        .unwrap_or_default();
    if let Ok(mut offset) = session.replay_offset.lock() {
        *offset = buffer.len();
    }
    buffer
}

/// Lock the gate that serialises the reader thread's "append to the replay
/// buffer + deliver" step against commands swapping the sink or reading the
/// replay.
pub(super) fn lock_output_gate(session: &PtySession) -> std::sync::MutexGuard<'_, ()> {
    session
        .output_gate
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Keep at most `max_bytes` from the tail of `s`, aligned to a UTF-8 char
/// boundary so slicing never panics on multi-byte characters.
fn truncate_snapshot_tail(mut s: String, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s;
    }
    let mut cut = s.len() - max_bytes;
    while cut < s.len() && !s.is_char_boundary(cut) {
        cut += 1;
    }
    s.drain(..cut);
    s
}

/// Replace the replay buffer with a frontend snapshot: the terminal the user
/// just left is now the whole history, and later output appends to it.
pub(super) fn apply_snapshot(session: &PtySession, snapshot: Option<String>) {
    let Some(snapshot) = snapshot else {
        return;
    };
    let capped = truncate_snapshot_tail(snapshot, MAX_DETACHED_BUFFER_BYTES);
    if let Ok(mut buffer) = session.output_buffer.lock() {
        buffer.replace(capped);
    }
    if let Ok(mut offset) = session.replay_offset.lock() {
        *offset = 0;
    }
}

/// Attach a new sink and read the replay in one atomic step: a chunk is either
/// still in the buffer (and replayed) or delivered live, never both and never
/// neither.
pub(super) fn switch_sink_on(session: &PtySession, output: Channel<PtyChunk>) -> String {
    let _gate = lock_output_gate(session);
    session.sink.set(output);
    take_full_replay(session)
}

/// Detach the current sink and (optionally) install the frontend snapshot of
/// what it had displayed, in one atomic step. Returns the detached channel so
/// a failed handover can restore it.
pub(super) fn switch_sink_off(
    session: &PtySession,
    snapshot: Option<String>,
) -> Option<Channel<PtyChunk>> {
    let _gate = lock_output_gate(session);
    let previous = session.sink.take();
    apply_snapshot(session, snapshot);
    previous
}

pub(super) fn seal_replay_offset(session: &PtySession) {
    if let (Ok(buffer), Ok(mut offset)) =
        (session.output_buffer.lock(), session.replay_offset.lock())
    {
        *offset = buffer.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_tail_truncates_at_utf8_char_boundary() {
        let small = "hello".to_string();
        assert_eq!(truncate_snapshot_tail(small, 10), "hello");

        // Each '€' is 3 bytes. 5 chars = 15 bytes; capping to 7 bytes must keep
        // the last 2 full chars (6 bytes) without panicking.
        let utf8 = "€€€€€".to_string();
        let capped = truncate_snapshot_tail(utf8, 7);
        assert_eq!(capped, "€€");
        assert!(capped.len() <= 7);

        let oversized = "x".repeat(MAX_DETACHED_BUFFER_BYTES + 1024);
        let capped = truncate_snapshot_tail(oversized, MAX_DETACHED_BUFFER_BYTES);
        assert_eq!(capped.len(), MAX_DETACHED_BUFFER_BYTES);
    }

    #[test]
    fn replay_buffer_trims_to_the_limit_and_updates_offset() {
        let buffer = Arc::new(Mutex::new(ReplayBuffer::new()));
        let offset = Arc::new(Mutex::new(100_000usize));

        // Push 4 KiB chunks so the final push crosses MAX + SLACK and triggers a trim.
        let chunk = "a".repeat(4096);
        let count = (MAX_DETACHED_BUFFER_BYTES + REPLAY_TRIM_SLACK_BYTES) / 4096 + 1;
        for _ in 0..count {
            append_to_output_buffer(&buffer, &offset, &chunk);
        }

        let guard = buffer.lock().unwrap();
        assert_eq!(guard.len(), MAX_DETACHED_BUFFER_BYTES);
        assert_eq!(guard.flatten().len(), guard.len());
        let dropped = count * 4096 - MAX_DETACHED_BUFFER_BYTES;
        assert_eq!(*offset.lock().unwrap(), 100_000 - dropped);
    }

    #[test]
    fn keystroke_sized_utf8_chunks_wrap_at_char_boundaries() {
        let mut buf = ReplayBuffer::new();
        let mut dropped = 0;
        let mut pushed = 0;
        // 1-char chunks of mixed width ('a' 1 byte, 'é' 2, '€' 3, '🦀' 4) many times
        // around the ring, so trims land inside multi-byte characters.
        for i in 0..400_000usize {
            let ch = ["a", "é", "€", "🦀"][i % 4];
            pushed += ch.len();
            dropped += buf.push(ch);
            assert!(buf.len() <= MAX_DETACHED_BUFFER_BYTES + REPLAY_TRIM_SLACK_BYTES);
        }
        assert_eq!(pushed - dropped, buf.len());
        let text = buf.flatten();
        assert_eq!(text.len(), buf.len(), "flatten must not need lossy repair");
        assert!(text.ends_with("a\u{e9}\u{20ac}\u{1f980}"));
    }

    #[test]
    fn replay_buffer_splits_single_oversized_utf8_chunk_safely() {
        let mut buf = ReplayBuffer::new();
        // '€' is 3 bytes; build a single chunk exceeding MAX + SLACK.
        let repeats = (MAX_DETACHED_BUFFER_BYTES + REPLAY_TRIM_SLACK_BYTES) / 3 + 10;
        let big = "€".repeat(repeats);
        let dropped = buf.push(&big);

        assert!(dropped > 0);
        assert!(buf.len() <= MAX_DETACHED_BUFFER_BYTES);
        assert_eq!(buf.len() % 3, 0);
        assert_eq!(buf.flatten().len(), buf.len());
    }

    #[test]
    fn replay_buffer_replace_and_flatten() {
        let mut buf = ReplayBuffer::new();
        assert!(buf.is_empty());
        buf.push("hello ");
        buf.push("world");
        assert_eq!(buf.flatten(), "hello world");

        buf.replace("snapshot".to_string());
        assert_eq!(buf.len(), 8);
        assert_eq!(buf.flatten(), "snapshot");

        buf.replace(String::new());
        assert!(buf.is_empty());
        assert_eq!(buf.flatten(), "");
    }
}

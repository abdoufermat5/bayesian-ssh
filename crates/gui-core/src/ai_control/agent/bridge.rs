//! PTY command execution and OSC 133 / output-stability completion waiter.

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Instant;

use uuid::Uuid;

use super::helpers::extract_new_output;
use super::types::{AgentHostBridge, CommandExecOutcome, CommandStepStatus, ExecTimings};
use crate::osc::{ShellRunState, is_likely_interactive_command};

/// Executes a command on `exec_session_id` and waits for OSC 133 completion,
/// buffer stability fallback, interactive wait detection, cancellation, or timeout.
pub(super) fn execute_command_and_wait(
    bridge: &dyn AgentHostBridge,
    exec_session_id: Uuid,
    command: &str,
    cancel: &AtomicBool,
    timings: ExecTimings,
) -> CommandExecOutcome {
    let baseline_blocks = bridge.get_block_count(exec_session_id);
    let baseline_tail = bridge.read_tail(exec_session_id, 80);

    if let Err(err) = bridge.send_command(exec_session_id, command) {
        return CommandExecOutcome {
            status: CommandStepStatus::Failed,
            exit_code: None,
            output_tail: format!("Failed to send command to terminal: {err}"),
            timed_out: false,
        };
    }

    if is_likely_interactive_command(command) {
        return CommandExecOutcome {
            status: CommandStepStatus::InteractiveWait,
            exit_code: None,
            output_tail: String::new(),
            timed_out: false,
        };
    }

    let deadline = Instant::now() + timings.timeout;
    let mut last_tail = baseline_tail.clone();
    let mut last_change_at = Instant::now();
    let mut saw_output_change = false;
    let mut saw_running = false;

    while Instant::now() < deadline {
        if cancel.load(Ordering::SeqCst) {
            return CommandExecOutcome {
                status: CommandStepStatus::Cancelled,
                exit_code: None,
                output_tail: extract_new_output(&baseline_tail, &last_tail),
                timed_out: false,
            };
        }

        let osc_state = bridge.read_osc_state(exec_session_id);
        let blocks = bridge.get_block_count(exec_session_id);

        if osc_state == ShellRunState::WaitingInput {
            let cur_tail = bridge.read_tail(exec_session_id, 80);
            return CommandExecOutcome {
                status: CommandStepStatus::InteractiveWait,
                exit_code: None,
                output_tail: extract_new_output(&baseline_tail, &cur_tail),
                timed_out: false,
            };
        }

        if blocks > baseline_blocks {
            let block = bridge.get_last_block(exec_session_id);
            let exit_code = block.as_ref().and_then(|b| b.exit_code);
            let output_tail = block
                .map(|b| b.output_tail)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| {
                    let cur = bridge.read_tail(exec_session_id, 80);
                    extract_new_output(&baseline_tail, &cur)
                });
            let status = if exit_code.is_none_or(|c| c == 0) {
                CommandStepStatus::Completed
            } else {
                CommandStepStatus::Failed
            };
            return CommandExecOutcome {
                status,
                exit_code,
                output_tail,
                timed_out: false,
            };
        }

        if osc_state == ShellRunState::Running {
            saw_running = true;
        } else if saw_running && matches!(osc_state, ShellRunState::Idle | ShellRunState::Prompt) {
            let cur_tail = bridge.read_tail(exec_session_id, 80);
            return CommandExecOutcome {
                status: CommandStepStatus::Completed,
                exit_code: None,
                output_tail: extract_new_output(&baseline_tail, &cur_tail),
                timed_out: false,
            };
        }

        let cur_tail = bridge.read_tail(exec_session_id, 80);
        if cur_tail != last_tail {
            saw_output_change = true;
            last_tail = cur_tail;
            last_change_at = Instant::now();
        } else if saw_output_change
            && !saw_running
            && last_change_at.elapsed() >= timings.stability_window
        {
            return CommandExecOutcome {
                status: CommandStepStatus::Completed,
                exit_code: None,
                output_tail: extract_new_output(&baseline_tail, &last_tail),
                timed_out: false,
            };
        }

        thread::sleep(timings.poll_interval);
    }

    CommandExecOutcome {
        status: CommandStepStatus::Failed,
        exit_code: None,
        output_tail: extract_new_output(&baseline_tail, &last_tail),
        timed_out: true,
    }
}

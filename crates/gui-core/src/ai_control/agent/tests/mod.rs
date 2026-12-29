//! Shared test fixtures for session AI agent tests.

mod policy_and_context;
mod runtime;

use std::sync::Mutex;

use anyhow::Result;
use chrono::Utc;
use uuid::Uuid;

use super::types::AgentHostBridge;
use crate::osc::{CommandBlock, ShellRunState};

pub(super) struct FakeHostBridge {
    sent: Mutex<Vec<(Uuid, String)>>,
    tail: Mutex<String>,
    osc_state: Mutex<ShellRunState>,
    blocks: Mutex<Vec<CommandBlock>>,
    auto_complete_exit: Option<i32>,
}

impl FakeHostBridge {
    pub(super) fn new_auto(exit_code: i32, output: &str) -> Self {
        Self {
            sent: Mutex::new(Vec::new()),
            tail: Mutex::new(output.to_string()),
            osc_state: Mutex::new(ShellRunState::Prompt),
            blocks: Mutex::new(Vec::new()),
            auto_complete_exit: Some(exit_code),
        }
    }

    pub(super) fn sent_commands(&self) -> Vec<(Uuid, String)> {
        self.sent.lock().unwrap().clone()
    }
}

impl AgentHostBridge for FakeHostBridge {
    fn send_command(&self, session_id: Uuid, command: &str) -> Result<()> {
        self.sent
            .lock()
            .unwrap()
            .push((session_id, command.to_string()));
        if let Some(code) = self.auto_complete_exit {
            let output = self.tail.lock().unwrap().clone();
            self.blocks.lock().unwrap().push(CommandBlock {
                id: Uuid::new_v4(),
                command: command.to_string(),
                cwd: Some("/srv/app".to_string()),
                exit_code: Some(code),
                started_at: Utc::now(),
                finished_at: Some(Utc::now()),
                output_tail: output,
            });
        }
        Ok(())
    }

    fn read_tail(&self, _session_id: Uuid, _max_lines: usize) -> String {
        self.tail.lock().unwrap().clone()
    }

    fn read_osc_state(&self, _session_id: Uuid) -> ShellRunState {
        *self.osc_state.lock().unwrap()
    }

    fn get_block_count(&self, _session_id: Uuid) -> usize {
        self.blocks.lock().unwrap().len()
    }

    fn get_last_block(&self, _session_id: Uuid) -> Option<CommandBlock> {
        self.blocks.lock().unwrap().last().cloned()
    }
}

//! Job scheduling, POSIX cron parsing, and unattended execution orchestration.

pub mod ai;
pub mod cron;
#[cfg(test)]
mod cron_tests;
pub mod engine;
pub mod executors;
pub mod guardrails;
pub mod install_timer;
pub mod notify;

pub use cron::*;
pub use engine::{
    TickOutcome, TriggerOutcome, run_daemon, runner_id, test_job_webhook, tick_once,
    trigger_job_now,
};
pub use guardrails::{
    GuardrailEvaluation, ResolvedTargets, evaluate_job_guardrails, resolve_targets,
};
pub use install_timer::{TimerInstallResult, install_os_timer};
pub use notify::validate_webhook_url;

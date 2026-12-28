//! The fixed tool set (design 5): definitions for MCP and the handlers behind them.
//!
//! No tools come from config, so a server can't change what a tool means after the fact
//! (no "rug pull"). Remote text only ever appears in fields named `untrusted_*`, next to a
//! `notice`; it is never placed in a description or anything else bssh controls.

mod convert;
mod definitions;
mod dispatch;
mod exec;
mod handoff;
mod hosts;
mod inputs;
mod names;
mod outputs;
mod read;
mod run_many;
mod run_state;
mod schedule;
mod snippets;
mod transfer;
mod tunnel;

pub use definitions::definitions;
pub use dispatch::call;
pub use exec::{MAX_COMMAND_BYTES, run_readonly_on};
pub use inputs::{
    ByteRange, ChangeIdArgs, CloseTunnelArgs, EditFileArgs, FetchArtifactArgs, HandoffSessionArgs,
    HostArgs, ListHostsArgs, ListSnippetsArgs, NoArgs, ObserveArgs, OpenTunnelArgs, PushFileArgs,
    ReadFileArgs, RequestAccessArgs, RunArgs, RunManyArgs, ScheduleCreateArgs, ScheduleGetArgs,
    ScheduleHistoryArgs, ScheduleListArgs, ScheduleToggleArgs, ScheduleTriggerArgs, ScopeArg,
    SearchLogsArgs, ServiceArgs, WaitApprovalArgs,
};
pub use names::{ALL_TOOLS, name_str, parse_tool};
pub use outputs::{
    AccessOut, ApplyOut, CloseTunnelOut, EditOut, EnforcementOut, ExecOut, FetchArtifactOut,
    FileOut, HandoffOut, HostEntry, HostInfoOut, HostListOut, NOTICE, ObserveOut, OpenTunnelOut,
    ProposeOut, PushFileOut, RedactionOut, RunManyEntry, RunManyOut, ScheduleCreateOut,
    ScheduleDiagnosisOut, ScheduleGetOut, ScheduleHistoryOut, ScheduleJobSummaryOut,
    ScheduleListOut, ScheduleRunOut, ScheduleRunTargetOut, ScheduleToggleOut, ScheduleTriggerOut,
    ServiceOut, SnippetEntryOut, SnippetListOut, SnippetParamOut, StatusOut, UndoOut,
    WaitApprovalOut,
};
pub use read::{READ_DEFAULT, READ_MAX, log_command};
pub use transfer::{FETCH_ARTIFACT_MAX_BYTES, PUSH_FILE_MAX_BYTES, artifacts_dir};

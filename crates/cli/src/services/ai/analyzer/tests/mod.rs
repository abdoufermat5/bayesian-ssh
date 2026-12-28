//! Table-driven tests for the analyzer. Each row is a command and the exact tag set
//! it must get. Rows named "bypass" try to make a risky command look harmless.

use super::*;
use crate::services::ai::types::RiskTag::{self, *};

const R: RiskTag = Read;
const W: RiskTag = Write;
const S: RiskTag = ServiceChange;
const D: RiskTag = Destructive;
const P: RiskTag = Privilege;
const N: RiskTag = Network;
const X: RiskTag = ExfilRisk;
const U: RiskTag = Unknown;

fn analyze(cmd: &str) -> Analysis {
    ShellAnalyzer::new().analyze(cmd)
}

/// Runs every row and reports all mismatches at once.
fn check(cases: &[(&str, &[RiskTag])]) {
    let mut failures = Vec::new();
    for (cmd, want) in cases {
        let got = analyze(cmd);
        let want_set: BTreeSet<RiskTag> = want.iter().copied().collect();
        if got.tags != want_set {
            failures.push(format!(
                "{cmd:?}\n    want {want_set:?}\n    got  {:?}\n    unknown: {:?}\n    commands: {:?}",
                got.tags,
                got.unknown_reason,
                got.commands
                    .iter()
                    .map(|c| format!("{} {:?} rule={:?}", c.program, c.args, c.rule))
                    .collect::<Vec<_>>()
            ));
        }
        if got.tags.contains(&Unknown) != got.unknown_reason.is_some()
            && got.commands.iter().all(|c| !c.tags.contains(&Unknown))
        {
            failures.push(format!("{cmd:?}: Unknown tag and unknown_reason disagree"));
        }
        if got.unknown_reason.is_some() && !got.tags.contains(&Unknown) {
            failures.push(format!("{cmd:?}: unknown_reason without the Unknown tag"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} rows failed:\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n")
    );
}

mod lexer_parser;
mod rules;

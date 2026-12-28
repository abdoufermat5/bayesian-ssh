//! The rule table: programs whose risk depends on the subcommand or flags.

use super::types::{Case, Rule};

const ANY: Case = Case {
    name: "",
    sub: &[],
    has: &[],
    lacks: &[],
    max_pos: None,
    tags: &[],
};

macro_rules! case {
    ($name:expr, [$($t:ident),*] $(, $k:ident : $v:expr)* $(,)?) => {
        super::super::types::Case {
            name: $name,
            tags: &[$(crate::services::ai::types::RiskTag::$t),*],
            $($k: $v,)*
            ..super::ANY
        }
    };
}

macro_rules! rule {
    ([$($p:expr),+], $g:expr, [$($c:expr),* $(,)?]) => {
        super::super::types::Rule {
            programs: &[$($p),+],
            globals: $g,
            cases: &[$($c),*],
        }
    };
}

mod cloud_k8s;
mod fs_net;
mod sys_pkg;

const EMPTY_RULE: Rule = Rule {
    programs: &[],
    globals: &[],
    cases: &[],
};

const fn copy_rule(r: &Rule) -> Rule {
    Rule {
        programs: r.programs,
        globals: r.globals,
        cases: r.cases,
    }
}

const TOTAL_RULES: usize = sys_pkg::RULES.len() + fs_net::RULES.len() + cloud_k8s::RULES.len();

const RULES_ARR: [Rule; TOTAL_RULES] = {
    let mut out = [const { EMPTY_RULE }; TOTAL_RULES];
    let mut idx = 0;

    let mut i = 0;
    while i < sys_pkg::RULES.len() {
        out[idx] = copy_rule(&sys_pkg::RULES[i]);
        idx += 1;
        i += 1;
    }
    let mut i = 0;
    while i < fs_net::RULES.len() {
        out[idx] = copy_rule(&fs_net::RULES[i]);
        idx += 1;
        i += 1;
    }
    let mut i = 0;
    while i < cloud_k8s::RULES.len() {
        out[idx] = copy_rule(&cloud_k8s::RULES[i]);
        idx += 1;
        i += 1;
    }

    out
};

pub(super) const RULES: &[Rule] = &RULES_ARR;

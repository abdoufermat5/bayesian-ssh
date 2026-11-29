use super::handler::{HostKeyVerdict, host_key_verdict};
use crate::config::HostKeyPolicy;
use crate::services::known_hosts::CheckResult;

fn mismatch() -> CheckResult {
    CheckResult::Mismatch {
        stored_fp: "SHA256:stored".into(),
        remote_fp: "SHA256:remote".into(),
    }
}

#[test]
fn known_good_key_is_accepted_under_every_policy() {
    for policy in [
        HostKeyPolicy::Strict,
        HostKeyPolicy::AcceptNew,
        HostKeyPolicy::Off,
    ] {
        assert_eq!(
            host_key_verdict(policy, &CheckResult::KnownGood),
            HostKeyVerdict::Accept,
            "{policy:?}"
        );
    }
}

#[test]
fn unknown_host_is_refused_only_under_strict() {
    assert_eq!(
        host_key_verdict(HostKeyPolicy::Strict, &CheckResult::Unknown),
        HostKeyVerdict::RefuseUnknown
    );
    for policy in [HostKeyPolicy::AcceptNew, HostKeyPolicy::Off] {
        assert_eq!(
            host_key_verdict(policy, &CheckResult::Unknown),
            HostKeyVerdict::AcceptAndPin,
            "{policy:?}"
        );
    }
}

#[test]
fn changed_key_is_refused_unless_checking_is_off() {
    for policy in [HostKeyPolicy::Strict, HostKeyPolicy::AcceptNew] {
        assert_eq!(
            host_key_verdict(policy, &mismatch()),
            HostKeyVerdict::RefuseMismatch,
            "{policy:?}"
        );
    }
    assert_eq!(
        host_key_verdict(HostKeyPolicy::Off, &mismatch()),
        HostKeyVerdict::Accept
    );
}

#[test]
fn revoked_key_is_refused_under_every_policy() {
    let revoked = CheckResult::Revoked {
        remote_fp: "SHA256:revoked".into(),
    };
    for policy in [
        HostKeyPolicy::Strict,
        HostKeyPolicy::AcceptNew,
        HostKeyPolicy::Off,
    ] {
        assert_eq!(
            host_key_verdict(policy, &revoked),
            HostKeyVerdict::RefuseRevoked,
            "{policy:?}"
        );
    }
}

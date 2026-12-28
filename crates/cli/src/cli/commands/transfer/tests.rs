use super::{
    HostSelector, UploadOptions, parse_upload_args, upload::split_targets, validate_upload_flags,
};
use std::path::PathBuf;

fn args(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn options(offset: u64, recursive: bool) -> UploadOptions {
    UploadOptions {
        dry_run: false,
        parallel: 1,
        offset,
        mode: 0o644,
        recursive,
    }
}

#[test]
fn three_positionals_are_targets_local_remote() {
    let plan = parse_upload_args(
        &args(&["web1,web2", "./a.tar", "/opt/"]),
        &HostSelector::Named,
    )
    .expect("valid");
    assert_eq!(plan.targets, vec!["web1", "web2"]);
    assert_eq!(plan.local, PathBuf::from("./a.tar"));
    assert_eq!(plan.remote, "/opt/");
}

#[test]
fn two_positionals_require_all_or_tag() {
    assert!(parse_upload_args(&args(&["./a.tar", "/opt/"]), &HostSelector::Named).is_err());
    let tagged = parse_upload_args(
        &args(&["./a.tar", "/opt/"]),
        &HostSelector::Tag("prod".to_string()),
    )
    .expect("valid with tag");
    assert!(tagged.targets.is_empty());
    assert_eq!(tagged.remote, "/opt/");
    let all =
        parse_upload_args(&args(&["./a.tar", "/opt/"]), &HostSelector::All).expect("valid --all");
    assert!(all.targets.is_empty());
}

#[test]
fn three_positionals_rejected_with_all() {
    assert!(parse_upload_args(&args(&["web1", "./a", "/opt/"]), &HostSelector::All).is_err());
}

#[test]
fn selector_from_flags_prefers_all_over_tag() {
    assert_eq!(HostSelector::from_flags(false, None), HostSelector::Named);
    assert_eq!(HostSelector::from_flags(true, None), HostSelector::All);
    assert_eq!(
        HostSelector::from_flags(false, Some("prod".to_string())),
        HostSelector::Tag("prod".to_string())
    );
    assert_eq!(
        HostSelector::from_flags(true, Some("prod".to_string())),
        HostSelector::All
    );
}

#[test]
fn comma_targets_are_trimmed_and_deduped_by_parser() {
    assert_eq!(
        split_targets(" web1 , web2 ,, db1 "),
        vec!["web1", "web2", "db1"]
    );
    assert!(split_targets(" , ").is_empty());
    // Empty target list is an error even at the right arity.
    assert!(parse_upload_args(&args(&[" , ", "./a", "/opt/"]), &HostSelector::Named).is_err());
}

#[test]
fn offset_rejected_for_multiple_hosts_or_recursive() {
    assert!(validate_upload_flags(&options(0, false), 4).is_ok());
    assert!(validate_upload_flags(&options(1024, false), 1).is_ok());
    assert!(validate_upload_flags(&options(1024, false), 2).is_err());
    assert!(validate_upload_flags(&options(1024, true), 1).is_err());
}

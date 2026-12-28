use super::config::{parse_cache_path_from_klist, parse_krb5_libdefaults};
use super::ticket::{has_ticket_in_output, is_no_ticket_output};

#[test]
fn parses_krb5_libdefaults() {
    let content = r#"
[libdefaults]
default_realm = EXAMPLE.COM
default_ccache_name = FILE:/tmp/krb5cc_%{uid}
"#;
    let (realm, principal, ccache) = parse_krb5_libdefaults(content);
    assert_eq!(realm.as_deref(), Some("EXAMPLE.COM"));
    assert!(principal.is_none());
    assert_eq!(ccache.as_deref(), Some("FILE:/tmp/krb5cc_%{uid}"));
}

#[test]
fn detects_no_ticket_message_without_matching_valid_cache_header() {
    let stdout = "";
    let combined = "klist: No credentials cache found (filename: /tmp/krb5cc_1000)\n";
    assert!(is_no_ticket_output(combined, stdout));
}

#[test]
fn does_not_treat_valid_heimdal_cache_as_missing_ticket() {
    let stdout = "Credentials cache: FILE:/tmp/krb5cc_1000\n\tPrincipal: alice@REALM\n";
    let combined = stdout;
    assert!(!is_no_ticket_output(combined, stdout));
    assert!(has_ticket_in_output(stdout));
}

#[test]
fn parses_cache_path_from_klist_error() {
    let output = "klist: No credentials cache found (filename: /tmp/krb5cc_1000)";
    assert_eq!(
        parse_cache_path_from_klist(output).as_deref(),
        Some("/tmp/krb5cc_1000")
    );
}

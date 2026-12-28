use super::*;
use std::path::Path;

#[test]
fn quiet_flag_inserted_once() {
    let mut argv = vec!["scp".to_string(), "-O".to_string()];
    quiet_scp_argv(&mut argv);
    quiet_scp_argv(&mut argv);
    assert_eq!(argv, ["scp", "-q", "-O"]);
}

fn conn(kerb: bool, bastion: Option<&str>) -> Connection {
    Connection {
        bastion: bastion.map(String::from),
        use_kerberos: kerb,
        ..Connection::new("x".into(), "target.example".into(), "alice".into(), 22)
    }
}

#[test]
fn direct_upload_argv() {
    let (argv, _guard) = build_scp_argv(
        &conn(false, None),
        Path::new("/tmp/file.txt"),
        "/remote/file.txt",
        false,
        Direction::Upload,
    )
    .unwrap();

    assert_eq!(argv[0], "scp");
    // Direct SCP uses modern SFTP mode (no -O legacy shell path injection).
    assert!(!argv.contains(&"-O".to_string()));
    assert!(argv.contains(&"-P".to_string()));
    assert!(argv.contains(&"22".to_string()));
    assert!(
        argv.last()
            .unwrap()
            .contains("alice@target.example:/remote/file.txt")
    );
}

#[test]
fn bastion_kerberos_upload_uses_wrapper() {
    let (argv, _guard) = build_scp_argv(
        &conn(true, Some("bastion.example")),
        Path::new("/tmp/file.txt"),
        "/remote/file.txt",
        false,
        Direction::Upload,
    )
    .unwrap();

    assert!(argv.contains(&"-S".to_string()));
    assert!(argv.contains(&"-O".to_string()));
}

#[test]
fn wrapper_forwards_the_agent_only_when_opted_in() {
    let plain = render_bastion_wrapper(SCP_WRAPPER_TEMPLATE, &conn(true, Some("b.example")));
    assert!(
        plain.contains("exec ssh -T -K \"$username\"@b.example "),
        "{plain}"
    );
    assert!(!plain.contains("-A "), "{plain}");

    let mut forwarded = conn(true, Some("b.example"));
    forwarded.forward_agent = true;
    let script = render_bastion_wrapper(SCP_WRAPPER_TEMPLATE, &forwarded);
    assert!(
        script.contains("exec ssh -A -T -K \"$username\"@b.example "),
        "{script}"
    );
}

#[test]
fn wrapper_uses_the_bastion_port_only_when_stored() {
    let mined = render_bastion_wrapper(SCP_WRAPPER_TEMPLATE, &conn(true, Some("b.example:2222")));
    assert!(
        mined.contains("-K -p 2222 \"$username\"@b.example "),
        "{mined}"
    );
    let plain = render_bastion_wrapper(SCP_WRAPPER_TEMPLATE, &conn(true, Some("b.example")));
    assert!(!plain.contains(" -p "), "{plain}");
}

#[test]
fn jump_host_upload_uses_proxy_jump() {
    let (argv, _guard) = build_scp_argv(
        &conn(false, Some("jump.example")),
        Path::new("/tmp/file.txt"),
        "/remote/file.txt",
        false,
        Direction::Upload,
    )
    .unwrap();

    assert!(argv.iter().any(|a| a.contains("ProxyJump")));
    assert!(!argv.contains(&"-S".to_string()));
}

#[test]
fn recursive_flag_added() {
    let (argv, _guard) = build_scp_argv(
        &conn(false, None),
        Path::new("/tmp/dir"),
        "/remote/dir",
        true,
        Direction::Upload,
    )
    .unwrap();

    assert!(argv.contains(&"-r".to_string()));
}

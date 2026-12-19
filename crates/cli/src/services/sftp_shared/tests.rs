use super::{build_ls_argv, parse_sftp_output};
use crate::models::Connection;
use std::os::unix::process::ExitStatusExt;
use std::process::{ExitStatus, Output};

fn conn(kerberos: bool, bastion: Option<&str>) -> Connection {
    Connection {
        bastion: bastion.map(Into::into),
        bastion_user: Some("jump".into()),
        use_kerberos: kerberos,
        ..Connection::new("web".into(), "web.internal".into(), "alice".into(), 2222)
    }
}

#[test]
fn listing_forwards_the_agent_only_when_opted_in() {
    let (argv, _) = build_ls_argv(&conn(true, None), "/", "accept-new", false);
    assert!(argv.contains(&"-K".to_string()));
    assert!(!argv.contains(&"-A".to_string()));

    let mut forwarded = conn(true, None);
    forwarded.forward_agent = true;
    let (argv, _) = build_ls_argv(&forwarded, "/", "accept-new", false);
    assert!(argv.contains(&"-A".to_string()) && argv.contains(&"-K".to_string()));
}

#[test]
fn listing_uses_the_bastion_port_only_when_stored() {
    let (argv, interactive) = build_ls_argv(
        &conn(true, Some("bastion.example")),
        "/",
        "accept-new",
        false,
    );
    assert!(interactive);
    assert!(!argv.contains(&"22".to_string()), "{argv:?}");
    assert!(argv.contains(&"jump@bastion.example".to_string()));

    let (argv, _) = build_ls_argv(
        &conn(true, Some("bastion.example:2222")),
        "/",
        "accept-new",
        false,
    );
    let port = argv.iter().position(|a| a == "-p").expect("-p present");
    assert_eq!(argv[port + 1], "2222");
    assert!(
        argv.contains(&"jump@bastion.example".to_string()),
        "{argv:?}"
    );
}

fn ok_output(stdout: &str) -> Output {
    Output {
        status: ExitStatus::from_raw(0),
        stdout: stdout.as_bytes().to_vec(),
        stderr: Vec::new(),
    }
}

#[test]
fn colored_long_iso_listing_parses_clean_names_and_dates() {
    let out = ok_output(
        "total 64\n\
         drwxr-xr-x  18 root root 4096 2026-10-01 12:00 \x1b[01;34m.\x1b[0m\n\
         drwxr-xr-x  18 root root 4096 2026-10-01 12:00 \x1b[01;34m..\x1b[0m\n\
         drwxr-xr-x   4 root root 4096 2026-09-30 08:15 \x1b[01;34mboot\x1b[0m\n\
         -rw-r--r--   1 root root  120 2026-09-29 07:00 \x1b[00mmy file.txt\x1b[0m\x1b(B\n",
    );
    let entries = parse_sftp_output(&out, "/").expect("parses");
    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["boot", "my file.txt"]);
    assert_eq!(entries[0].path, "/boot");
    assert!(entries[0].is_dir);
    assert_eq!(entries[0].modified, "2026-09-30 08:15");
    assert_eq!(entries[1].size, 120);
}

#[test]
fn classic_date_format_still_parses() {
    let out = ok_output("-rw-r--r-- 1 me me 42 Oct  1 12:00 notes.md\n");
    let entries = parse_sftp_output(&out, "/home/me").expect("parses");
    assert_eq!(entries[0].name, "notes.md");
    assert_eq!(entries[0].modified, "Oct 1 12:00");
    assert_eq!(entries[0].path, "/home/me/notes.md");
}

#[test]
fn validate_remote_path_rejects_dangerous_and_malformed_inputs() {
    use super::validate_remote_path;

    for bad in [
        "",
        "   ",
        "\t",
        "/tmp/a\0b",
        "/tmp/a\nb",
        "/tmp/a\rb",
        "/tmp/a\n",
        "/",
        "///",
        "~",
        "~/",
        ".",
        "./",
        "..",
        "../",
        "/var/www/.",
        "/var/www/./",
        "/var/www/..",
        "/var/www/../",
    ] {
        assert!(
            validate_remote_path(bad, false).is_err(),
            "expected Err for {bad:?}"
        );
    }

    // Root is allowed only when `allow_root` is true, while control chars
    // and empty paths remain rejected.
    assert_eq!(validate_remote_path("/", true), Ok("/"));
    assert!(validate_remote_path("", true).is_err());
    assert!(validate_remote_path("/\0", true).is_err());
    assert!(validate_remote_path("/\n", true).is_err());
}

#[test]
fn validate_remote_path_accepts_normal_paths() {
    use super::validate_remote_path;

    for good in [
        "/var/www/app.log",
        "~/notes.txt",
        "/tmp/my file.txt",
        "/tmp/.env",
        "/tmp/..hidden",
        "relative/file.tar.gz",
    ] {
        assert_eq!(validate_remote_path(good, false), Ok(good));
    }
}

#[test]
fn quote_remote_path_escapes_single_quotes_and_preserves_tilde() {
    use super::{build_ls_command, quote_remote_path};
    for (input, expected) in [
        ("~", "~"),
        ("/tmp/my file.txt", "'/tmp/my file.txt'"),
        ("/tmp/it's;rm -rf /", "'/tmp/it'\"'\"'s;rm -rf /'"),
        ("~/my 'notes'.txt", "~/'my '\"'\"'notes'\"'\"'.txt'"),
    ] {
        assert_eq!(quote_remote_path(input), expected);
    }
    assert!(build_ls_command("~").contains(" -- ~ "));
    assert!(build_ls_command("~/docs").contains(" -- ~/'docs' "));
}

#[test]
fn listing_caps_password_prompts_when_askpass_is_in_use() {
    let (argv, _) = build_ls_argv(&conn(false, None), "/", "accept-new", true);
    assert!(
        argv.iter().any(|a| a == "NumberOfPasswordPrompts=1"),
        "{argv:?}"
    );
    assert!(!argv.iter().any(|a| a == "BatchMode=yes"), "{argv:?}");

    let (argv, _) = build_ls_argv(&conn(false, Some("jump.example")), "/", "accept-new", true);
    let proxy = argv
        .iter()
        .find(|a| a.starts_with("ProxyCommand="))
        .expect("ProxyCommand");
    assert!(proxy.contains("NumberOfPasswordPrompts=1"), "{proxy}");
    assert!(!proxy.contains("BatchMode=yes"), "{proxy}");
}

#[test]
fn listing_uses_batch_mode_without_stored_password() {
    let (argv, _) = build_ls_argv(&conn(false, None), "/", "accept-new", false);
    assert!(argv.iter().any(|a| a == "BatchMode=yes"), "{argv:?}");
    assert!(
        !argv.iter().any(|a| a == "NumberOfPasswordPrompts=1"),
        "{argv:?}"
    );
}

#[test]
fn native_sftp_falls_back_on_password_host_permanent_errors() {
    use super::sftp_should_fallback;
    use crate::services::transport::TransportError;

    let fallback = TransportError::fallback(anyhow::anyhow!("no sftp"));
    let permanent = TransportError::permanent(anyhow::anyhow!("auth failed"));
    assert!(sftp_should_fallback(&fallback, false));
    assert!(sftp_should_fallback(&permanent, true));
    assert!(!sftp_should_fallback(&permanent, false));
}

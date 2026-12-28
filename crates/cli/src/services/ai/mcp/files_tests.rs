use super::*;

#[test]
fn paths_are_quoted_for_the_remote_shell() {
    assert_eq!(sh_quote("/var/log/app.log"), "/var/log/app.log");
    assert_eq!(
        sh_quote("/etc/my app/x;rm -rf ~"),
        "'/etc/my app/x;rm -rf ~'"
    );
    assert_eq!(sh_quote("/a'b"), "'/a'\"'\"'b'");
    assert_eq!(sh_quote(""), "''");
}

#[test]
fn write_exec_script_uses_mktemp_masks_mode_and_chains_cleanup() {
    let cmd = build_write_exec_cmd("/etc/my app/conf", b"hello", Some(0o100640));
    assert!(
        cmd.contains("t=$(mktemp \"$(dirname -- '/etc/my app/conf')/.bssh.XXXXXX\") || exit 1;"),
        "{cmd}"
    );
    assert!(cmd.contains("chmod 640 -- \"$t\" &&"), "{cmd}");
    assert!(cmd.contains("mv -f -- \"$t\" '/etc/my app/conf'"), "{cmd}");
    assert!(
        cmd.contains("[ $_bssh_w -eq 0 ] || rm -f -- \"$t\""),
        "{cmd}"
    );
    assert!(!cmd.contains(".bssh-$$.tmp"), "{cmd}");
}

#[test]
fn base64_cap_fits_wrapped_pty_output_of_a_full_window() {
    for len in [0, 1, 1000, 256 * 1024, EXEC_STREAM_WINDOW_BYTES as usize] {
        let encoded = base64::engine::general_purpose::STANDARD.encode(vec![0xA5; len]);
        // GNU and BusyBox wrap at 76 columns; a PTY turns each `\n` into `\r\n`.
        let wrapped: usize = encoded
            .as_bytes()
            .chunks(76)
            .map(|line| line.len() + 2)
            .sum();
        assert!(wrapped <= base64_output_cap(len), "{len}: {wrapped}");
    }
}

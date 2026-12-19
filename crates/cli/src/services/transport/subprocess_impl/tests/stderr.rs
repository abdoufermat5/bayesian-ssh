#[test]
fn summarize_ssh_stderr_joins_non_empty_lines_and_bounds_length() {
    use super::super::ssh_transport::summarize_ssh_stderr;
    let text = "\n  Warning: Permanently added 'host'  \n\nError: remote port forwarding failed\n";
    assert_eq!(
        summarize_ssh_stderr(text),
        "Warning: Permanently added 'host' | Error: remote port forwarding failed"
    );
    let huge = "x".repeat(5000);
    assert!(summarize_ssh_stderr(&huge).len() <= 1024);
}

use super::*;

#[test]
fn short_ai_dirs_keep_their_runs_dir() {
    let ai = Path::new("/tmp/bssh-test/ai");
    assert_eq!(runs_dir(ai), ai.join("runs"));
}

#[test]
fn long_ai_dirs_get_a_short_stable_socket_dir() {
    let ai = Path::new("/home/ana/.config/bayesian-ssh/environments/a-long-environment-name/ai");
    let dir = runs_dir(ai);
    assert!(!dir.starts_with(ai));
    assert_eq!(dir, runs_dir(ai), "server and clients must agree");
    let sock = socket_path(ai, "6d6397f0-01bf-4655-a5a5-c5d2ae1dbc09");
    assert!(
        sock.as_os_str().len() <= MAX_SOCKET_PATH,
        "{}",
        sock.display()
    );
    let other =
        Path::new("/home/ana/.config/bayesian-ssh/environments/another-long-environment/ai");
    assert_ne!(runs_dir(other), dir);
}

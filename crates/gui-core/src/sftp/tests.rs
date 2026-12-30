use super::*;

#[test]
fn joins_and_normalizes_remote_paths() {
    assert_eq!(join_remote_path("/", "etc"), "/etc");
    assert_eq!(join_remote_path("/var/log/", "syslog"), "/var/log/syslog");
    assert_eq!(join_remote_path("~", "notes.txt"), "~/notes.txt");
    assert_eq!(join_remote_path(".", "file.rs"), "file.rs");
    assert_eq!(parent_remote_path("/var/log/nginx/"), "/var/log");
    assert_eq!(parent_remote_path("/var"), "/");
    assert_eq!(parent_remote_path("/"), "/");
    assert_eq!(parent_remote_path("~/app/src"), "~/app");
    assert_eq!(parent_remote_path("~/app"), "~");
}

#[test]
fn formats_unix_permissions() {
    assert_eq!(format_unix_mode(0o755, true, false), "drwxr-xr-x");
    assert_eq!(format_unix_mode(0o644, false, false), "-rw-r--r--");
    assert_eq!(format_unix_mode(0o777, false, true), "lrwxrwxrwx");
}

#[test]
fn snapshot_transitions_is_active_and_transfer_cleanup() {
    let state = RemoteSftpState::new(EventBus::new());
    assert_eq!(state.revision(), 0);
    assert!(!state.is_active());
    assert!(state.snapshot().connected_host_id.is_none());

    let completed_id = Uuid::new_v4();
    let running_id = Uuid::new_v4();
    {
        let mut guard = state.inner.lock().unwrap();
        guard.entries = Arc::new(vec![RemoteSftpEntry {
            name: "app.log".to_string(),
            path: "/var/log/app.log".to_string(),
            is_dir: false,
            size: 512,
            permissions: "-rw-r--r--".to_string(),
            modified: "2026-01-01 00:00".to_string(),
        }]);
        guard.transfers.push(TransferJob {
            id: completed_id,
            direction: TransferDirection::Upload,
            local_path: PathBuf::from("/tmp/a.txt"),
            remote_path: "/home/u/a.txt".to_string(),
            file_name: "a.txt".to_string(),
            bytes_done: 100,
            bytes_total: 100,
            status: TransferStatus::Completed,
        });
        guard.transfers.push(TransferJob {
            id: running_id,
            direction: TransferDirection::Download,
            local_path: PathBuf::from("/tmp/b.txt"),
            remote_path: "/home/u/b.txt".to_string(),
            file_name: "b.txt".to_string(),
            bytes_done: 40,
            bytes_total: 100,
            status: TransferStatus::Running,
        });
        guard.update_transfer(running_id, |j| j.bytes_done = 75);
    }

    assert!(state.is_active());
    assert!(state.revision() > 0);
    let entries_a = state.entries_shared();
    let entries_b = state.entries_shared();
    assert!(Arc::ptr_eq(&entries_a, &entries_b));
    assert_eq!(state.snapshot().transfers[1].bytes_done, 75);
    state.clear_completed_transfers();
    let snap = state.snapshot();
    assert_eq!(snap.transfers.len(), 1);
    assert_eq!(snap.transfers[0].id, running_id);

    {
        let mut guard = state.inner.lock().unwrap();
        guard.update_transfer(running_id, |j| j.status = TransferStatus::Completed);
    }
    assert!(!state.is_active());

    state.disconnect();
    assert!(state.snapshot().cwd.is_empty());
    assert!(state.entries_shared().is_empty());
}

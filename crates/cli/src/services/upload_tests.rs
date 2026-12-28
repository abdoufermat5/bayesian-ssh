use super::{local_basename, resolve_remote_path};
use std::path::Path;

#[test]
fn trailing_slash_joins_file_basename() {
    assert_eq!(
        resolve_remote_path("/opt/releases/", "app.tar.gz", false, false),
        "/opt/releases/app.tar.gz"
    );
    assert_eq!(
        resolve_remote_path("/", "app.tar.gz", false, false),
        "/app.tar.gz"
    );
    // No trailing slash and not known to be a dir: kept verbatim.
    assert_eq!(
        resolve_remote_path("/opt/releases/app.tar.gz", "app.tar.gz", false, false),
        "/opt/releases/app.tar.gz"
    );
}

#[test]
fn existing_remote_dir_joins_file_basename() {
    assert_eq!(
        resolve_remote_path("/opt/app", "app.tar.gz", false, true),
        "/opt/app/app.tar.gz"
    );
}

#[test]
fn directory_upload_keeps_destination() {
    // A recursive directory upload is copied into the destination as-is.
    assert_eq!(
        resolve_remote_path("/etc/myapp/", "myapp", true, false),
        "/etc/myapp/"
    );
    assert_eq!(
        resolve_remote_path("/etc/myapp", "myapp", true, false),
        "/etc/myapp"
    );
}

#[test]
fn basename_of_relative_paths() {
    assert_eq!(
        local_basename(Path::new("./deploy.tar.gz")),
        "deploy.tar.gz"
    );
    assert_eq!(local_basename(Path::new("config/")), "config");
    assert_eq!(local_basename(Path::new("/a/b/c.bin")), "c.bin");
}

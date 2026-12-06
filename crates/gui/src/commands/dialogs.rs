use super::{AllowedPaths, CommandError};
use std::path::PathBuf;
use tauri::State;

#[tauri::command]
pub async fn pick_key_file(
    window: tauri::WebviewWindow,
    allowed: State<'_, AllowedPaths>,
) -> Result<Option<String>, CommandError> {
    let ssh_dir = dirs::home_dir().map(|h| h.join(".ssh"));

    let mut dialog = rfd::AsyncFileDialog::new()
        .set_title("Select SSH Private Key")
        .set_parent(&window);

    if let Some(ref path) = ssh_dir
        && path.exists()
    {
        dialog = dialog.set_directory(path);
    }

    let _ = window.minimize();
    let file = dialog.pick_file().await.map(|h| h.path().to_path_buf());
    let _ = window.unminimize();
    let _ = window.set_focus();

    if let Some(ref p) = file {
        allowed.allow_read_file(p);
        if p.extension().is_none_or(|e| e != "pub") {
            allowed.allow_read_file(&PathBuf::from(format!("{}.pub", p.display())));
        }
    }

    Ok(file.map(|p| p.to_string_lossy().to_string()))
}

#[tauri::command]
pub async fn pick_ssh_config_file(
    window: tauri::WebviewWindow,
    allowed: State<'_, AllowedPaths>,
) -> Result<Option<String>, CommandError> {
    let ssh_dir = dirs::home_dir().map(|h| h.join(".ssh"));

    let mut dialog = rfd::AsyncFileDialog::new()
        .set_title("Select SSH Config File")
        .add_filter("SSH Config", &["config", "conf"])
        .set_parent(&window);

    if let Some(ref path) = ssh_dir
        && path.exists()
    {
        dialog = dialog.set_directory(path);
    }

    let _ = window.minimize();
    let file = dialog.pick_file().await.map(|h| h.path().to_path_buf());
    let _ = window.unminimize();
    let _ = window.set_focus();

    if let Some(ref p) = file {
        allowed.allow_read_file(p);
    }

    Ok(file.map(|p| p.to_string_lossy().to_string()))
}

#[tauri::command]
pub async fn pick_upload_files(
    window: tauri::WebviewWindow,
    allowed: State<'_, AllowedPaths>,
) -> Result<Vec<String>, CommandError> {
    let mut dialog = rfd::AsyncFileDialog::new()
        .set_title("Select Files to Upload")
        .set_parent(&window);

    if let Some(home) = dirs::home_dir() {
        dialog = dialog.set_directory(home);
    }

    let _ = window.minimize();
    let files: Vec<PathBuf> = dialog
        .pick_files()
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|h| h.path().to_path_buf())
        .collect();
    let _ = window.unminimize();
    let _ = window.set_focus();

    for p in &files {
        allowed.allow_read_file(p);
    }

    Ok(files
        .into_iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect())
}

#[tauri::command]
pub async fn pick_upload_folder(
    window: tauri::WebviewWindow,
    allowed: State<'_, AllowedPaths>,
) -> Result<Option<String>, CommandError> {
    let mut dialog = rfd::AsyncFileDialog::new()
        .set_title("Select Folder to Upload")
        .set_parent(&window);

    if let Some(home) = dirs::home_dir() {
        dialog = dialog.set_directory(home);
    }

    let _ = window.minimize();
    let folder = dialog.pick_folder().await.map(|h| h.path().to_path_buf());
    let _ = window.unminimize();
    let _ = window.set_focus();

    if let Some(ref p) = folder {
        allowed.allow_dir(p);
    }

    Ok(folder.map(|p| p.to_string_lossy().to_string()))
}

#[tauri::command]
pub async fn save_backup_file(
    window: tauri::WebviewWindow,
    allowed: State<'_, AllowedPaths>,
) -> Result<Option<String>, CommandError> {
    let mut dialog = rfd::AsyncFileDialog::new()
        .set_title("Export Bayesian SSH Backup")
        .set_file_name("bayesian-ssh-backup.json")
        .add_filter("JSON Backup (*.json)", &["json"])
        .add_filter("Encrypted Backup (*.enc)", &["enc"])
        .add_filter("All Files", &["*"])
        .set_parent(&window);

    if let Some(home) = dirs::home_dir() {
        dialog = dialog.set_directory(home);
    }

    let _ = window.minimize();
    let file = dialog.save_file().await.map(|h| h.path().to_path_buf());
    let _ = window.unminimize();
    let _ = window.set_focus();

    if let Some(ref p) = file {
        allowed.allow_write_file(p);
    }

    Ok(file.map(|p| p.to_string_lossy().to_string()))
}

#[tauri::command]
pub async fn pick_backup_file(
    window: tauri::WebviewWindow,
    allowed: State<'_, AllowedPaths>,
) -> Result<Option<String>, CommandError> {
    let mut dialog = rfd::AsyncFileDialog::new()
        .set_title("Select Bayesian SSH Backup File")
        .add_filter("Backup Files (*.json, *.enc)", &["json", "enc", "bak"])
        .add_filter("All Files", &["*"])
        .set_parent(&window);

    if let Some(home) = dirs::home_dir() {
        dialog = dialog.set_directory(home);
    }

    let _ = window.minimize();
    let file = dialog.pick_file().await.map(|h| h.path().to_path_buf());
    let _ = window.unminimize();
    let _ = window.set_focus();

    if let Some(ref p) = file {
        allowed.allow_read_file(p);
    }

    Ok(file.map(|p| p.to_string_lossy().to_string()))
}

#[tauri::command]
pub async fn save_remote_file(
    window: tauri::WebviewWindow,
    allowed: State<'_, AllowedPaths>,
    default_name: String,
) -> Result<Option<String>, CommandError> {
    let file_name = std::path::Path::new(default_name.trim())
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("download");

    let mut dialog = rfd::AsyncFileDialog::new()
        .set_title("Save Remote File")
        .set_file_name(file_name)
        .set_parent(&window);

    if let Some(dir) = dirs::download_dir()
        .filter(|p| p.exists())
        .or_else(dirs::home_dir)
    {
        dialog = dialog.set_directory(dir);
    }

    let _ = window.minimize();
    let file = dialog.save_file().await.map(|h| h.path().to_path_buf());
    let _ = window.unminimize();
    let _ = window.set_focus();

    if let Some(ref p) = file {
        allowed.allow_write_file(p);
    }

    Ok(file.map(|p| p.to_string_lossy().to_string()))
}

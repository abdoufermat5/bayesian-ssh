use std::fs;
use std::path::PathBuf;

use chrono::{DateTime, Utc};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size_bytes: u64,
    pub mode_str: String,
    pub modified: String,
}

#[derive(Debug, Clone)]
pub struct LocalFileBrowser {
    pub cwd: PathBuf,
    pub show_hidden: bool,
    pub entries: Vec<FileEntry>,
    pub last_error: Option<String>,
}

impl Default for LocalFileBrowser {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalFileBrowser {
    pub fn new() -> Self {
        let cwd = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        let mut browser = Self {
            cwd,
            show_hidden: false,
            entries: Vec::new(),
            last_error: None,
        };
        browser.refresh();
        browser
    }

    pub fn refresh(&mut self) {
        let read_dir = match fs::read_dir(&self.cwd) {
            Ok(rd) => {
                self.last_error = None;
                rd
            }
            Err(err) => {
                self.entries.clear();
                self.last_error = Some(err.to_string());
                return;
            }
        };

        let mut entries = Vec::new();
        for item in read_dir {
            let Ok(dir_entry) = item else {
                continue;
            };
            let name = dir_entry.file_name().to_string_lossy().into_owned();
            if !self.show_hidden && name.starts_with('.') {
                continue;
            }

            let path = dir_entry.path();
            let meta = dir_entry
                .metadata()
                .or_else(|_| fs::symlink_metadata(&path))
                .ok();
            let is_dir = meta.as_ref().is_some_and(fs::Metadata::is_dir);
            let size_bytes = meta.as_ref().map_or(0, fs::Metadata::len);
            let mode_str = format_mode(meta.as_ref(), is_dir);
            let modified = meta
                .as_ref()
                .and_then(|m| m.modified().ok())
                .map(|st| {
                    let dt: DateTime<Utc> = st.into();
                    dt.format("%Y-%m-%d %H:%M").to_string()
                })
                .unwrap_or_else(|| "-".to_string());

            entries.push(FileEntry {
                name,
                path,
                is_dir,
                size_bytes,
                mode_str,
                modified,
            });
        }

        entries.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| {
                    a.name
                        .to_ascii_lowercase()
                        .cmp(&b.name.to_ascii_lowercase())
                })
                .then_with(|| a.name.cmp(&b.name))
        });

        self.entries = entries;
    }

    pub fn navigate_to(&mut self, path: PathBuf) {
        self.cwd = path;
        self.refresh();
    }

    pub fn navigate_up(&mut self) {
        if let Some(parent) = self.cwd.parent() {
            self.cwd = parent.to_path_buf();
            self.refresh();
        }
    }

    pub fn toggle_hidden(&mut self) {
        self.show_hidden = !self.show_hidden;
        self.refresh();
    }
}

fn format_mode(meta: Option<&fs::Metadata>, is_dir: bool) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Some(m) = meta {
            let mode = m.permissions().mode();
            let kind = if m.file_type().is_symlink() {
                'l'
            } else if is_dir {
                'd'
            } else {
                '-'
            };
            let bits = [
                (0o400, 'r'),
                (0o200, 'w'),
                (0o100, 'x'),
                (0o040, 'r'),
                (0o020, 'w'),
                (0o010, 'x'),
                (0o004, 'r'),
                (0o002, 'w'),
                (0o001, 'x'),
            ];
            let mut out = String::with_capacity(10);
            out.push(kind);
            for (mask, ch) in bits {
                out.push(if mode & mask != 0 { ch } else { '-' });
            }
            return out;
        }
    }

    #[cfg(not(unix))]
    let _ = meta;

    if is_dir {
        "dir".to_string()
    } else {
        "file".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_lists_sorts_filters_and_navigates() {
        let tmp = tempfile::tempdir().expect("create tempdir");
        let sub_dir = tmp.path().join("z_dir");
        fs::create_dir(&sub_dir).expect("create subdir");
        fs::write(tmp.path().join("beta.txt"), b"hello").expect("write beta");
        fs::write(tmp.path().join("Alpha.txt"), b"world!").expect("write alpha");
        fs::write(tmp.path().join(".hidden"), b"secret").expect("write hidden");

        let mut browser = LocalFileBrowser::new();
        browser.navigate_to(tmp.path().to_path_buf());

        assert!(browser.last_error.is_none());
        let names: Vec<&str> = browser.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["z_dir", "Alpha.txt", "beta.txt"]);
        assert!(browser.entries[0].is_dir);
        assert_eq!(browser.entries[1].size_bytes, 6);
        assert_eq!(browser.entries[2].size_bytes, 5);
        #[cfg(unix)]
        {
            assert!(browser.entries[0].mode_str.starts_with('d'));
            assert_eq!(browser.entries[0].mode_str.len(), 10);
            assert!(browser.entries[1].mode_str.starts_with('-'));
        }

        browser.toggle_hidden();
        assert!(browser.show_hidden);
        assert!(browser.entries.iter().any(|e| e.name == ".hidden"));

        browser.navigate_to(sub_dir);
        assert!(browser.entries.is_empty());
        browser.navigate_up();
        assert_eq!(browser.cwd, tmp.path());

        browser.navigate_to(tmp.path().join("does-not-exist-9999"));
        assert!(browser.last_error.is_some());
        assert!(browser.entries.is_empty());
    }
}

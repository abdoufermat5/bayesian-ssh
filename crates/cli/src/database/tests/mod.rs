mod connections;
mod schema_v15_v16;
mod schema_v7_v14;

use super::Database;
use crate::config::AppConfig;
use crate::models::Connection;

pub(super) fn open(dir: &std::path::Path) -> Database {
    let config = AppConfig {
        database_path: dir.join("test.db"),
        ..Default::default()
    };
    Database::new(&config).unwrap()
}

pub(super) fn sample(name: &str) -> Connection {
    Connection::new(name.into(), "h.example.com".into(), "u".into(), 22)
}

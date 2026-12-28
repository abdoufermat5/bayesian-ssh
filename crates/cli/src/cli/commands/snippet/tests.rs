use super::handlers::*;
use super::*;
use crate::config::AppConfig;
use crate::models::SnippetRisk;

#[test]
fn parse_kv_params_handles_equals_in_value() {
    let map = parse_kv_params(&[
        "service=nginx".to_string(),
        "filter=a=b=c".to_string(),
        "empty=".to_string(),
    ])
    .unwrap();
    assert_eq!(map.get("service").map(String::as_str), Some("nginx"));
    assert_eq!(map.get("filter").map(String::as_str), Some("a=b=c"));
    assert_eq!(map.get("empty").map(String::as_str), Some(""));
}

#[test]
fn parse_kv_params_rejects_malformed_entries() {
    assert!(parse_kv_params(&["no_equals".to_string()]).is_err());
    assert!(parse_kv_params(&["1bad=val".to_string()]).is_err());
}

#[test]
fn crud_export_and_import_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let config = AppConfig {
        database_path: dir.path().join("test.db"),
        ..Default::default()
    };
    let db = Database::new(&config).unwrap();

    execute_add(
        &db,
        "tail-logs".to_string(),
        vec!["journalctl -u {{service}} -n {{lines}}".to_string()],
        Some("Tail systemd logs".to_string()),
        vec!["ops".to_string(), "logs".to_string()],
        SnippetRisk::Readonly,
        vec!["lines:100".to_string()],
    )
    .unwrap();

    let saved = db.snippet("tail-logs").unwrap().unwrap();
    assert_eq!(saved.params.len(), 2);
    assert_eq!(saved.params[0].name, "service");
    assert!(saved.params[0].required);
    assert_eq!(saved.params[1].name, "lines");
    assert_eq!(saved.params[1].default.as_deref(), Some("100"));

    execute_edit(
        &db,
        "tail-logs",
        None,
        Some("Updated description".to_string()),
        Some(SnippetRisk::Mutating),
        Some(vec!["prod".to_string()]),
        vec![],
    )
    .unwrap();
    let edited = db.snippet("tail-logs").unwrap().unwrap();
    assert_eq!(edited.description.as_deref(), Some("Updated description"));
    assert_eq!(edited.risk, SnippetRisk::Mutating);
    assert_eq!(edited.tags, vec!["prod"]);

    // Export to file, remove, and re-import.
    let export_file = dir.path().join("snippets.json");
    execute_export(&db, Some(export_file.to_string_lossy().into_owned()), None).unwrap();

    execute_remove(&db, "tail-logs").unwrap();
    assert!(db.snippet("tail-logs").unwrap().is_none());

    execute_import(&db, &export_file.to_string_lossy(), false).unwrap();
    let reimported = db.snippet("tail-logs").unwrap().unwrap();
    assert_eq!(reimported.body, edited.body);
    assert_eq!(reimported.risk, SnippetRisk::Mutating);

    // Overwrite updates existing in place without failing.
    execute_import(&db, &export_file.to_string_lossy(), true).unwrap();
    assert_eq!(db.list_snippets().unwrap().len(), 1);
}

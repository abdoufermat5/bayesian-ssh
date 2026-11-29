use super::{FeatureCounts, RankContext, context_factor};
use crate::config::AppConfig;
use crate::database::Database;
use crate::models::{Connection, Session, SessionContext};
use tempfile::tempdir;

#[test]
fn predictive_context_factor() {
    // No usable feature -> 1.0
    let (factor, lrs) = context_factor(&[None, None, None], 10, 20);
    assert_eq!(factor, 1.0);
    assert_eq!(lrs, [None, None, None]);

    // Feature with global < 3 is ignored -> 1.0
    let (factor, lrs) = context_factor(
        &[Some(FeatureCounts { hits: 2, global: 2 }), None, None],
        5,
        10,
    );
    assert_eq!(factor, 1.0);
    assert_eq!(lrs, [None, None, None]);

    // Strong positive feature raises factor and clamps at 8.0
    let (factor_high, lrs_high) = context_factor(
        &[
            Some(FeatureCounts {
                hits: 10,
                global: 10,
            }),
            Some(FeatureCounts {
                hits: 10,
                global: 10,
            }),
            None,
        ],
        10,
        100,
    );
    assert!(lrs_high[0].unwrap() > 1.0);
    assert_eq!(factor_high, 8.0);

    // Strong negative evidence clamps at 0.25
    let (factor_low, _) = context_factor(
        &[
            Some(FeatureCounts {
                hits: 0,
                global: 50,
            }),
            None,
            None,
        ],
        20,
        55,
    );
    assert_eq!(factor_low, 0.25);

    // Connection with 0 sessions stays finite
    let (factor_zero, lrs_zero) = context_factor(
        &[Some(FeatureCounts { hits: 0, global: 5 }), None, None],
        0,
        10,
    );
    assert!(factor_zero.is_finite());
    assert!(lrs_zero[0].unwrap().is_finite());
}

#[test]
fn predictive_ranking_by_git_root() {
    let dir = tempdir().unwrap();
    let config = AppConfig {
        database_path: dir.path().join("test.db"),
        ..Default::default()
    };
    let db = Database::new(&config).unwrap();

    let conn_a = Connection::new("host-a".into(), "a.example.com".into(), "root".into(), 22);
    let conn_b = Connection::new("host-b".into(), "b.example.com".into(), "root".into(), 22);
    db.add_connection(&conn_a).unwrap();
    db.add_connection(&conn_b).unwrap();

    for _ in 0..5 {
        let mut s_a = Session::new(conn_a.clone());
        s_a.context = SessionContext {
            git_root: Some("/r/a".into()),
            ..Default::default()
        };
        s_a.mark_terminated(0);
        db.add_session(&s_a).unwrap();

        let mut s_b = Session::new(conn_b.clone());
        s_b.context = SessionContext {
            git_root: Some("/r/b".into()),
            ..Default::default()
        };
        s_b.mark_terminated(0);
        db.add_session(&s_b).unwrap();
    }

    let preds_a = db
        .predict(
            &RankContext {
                git_root: Some("/r/a".into()),
                ..Default::default()
            },
            10,
        )
        .unwrap();
    assert_eq!(preds_a[0].connection.name, "host-a");
    assert_eq!(preds_a[1].connection.name, "host-b");

    let preds_b = db
        .predict(
            &RankContext {
                git_root: Some("/r/b".into()),
                ..Default::default()
            },
            10,
        )
        .unwrap();
    assert_eq!(preds_b[0].connection.name, "host-b");
    assert_eq!(preds_b[1].connection.name, "host-a");
}

#[test]
fn predictive_ranking_by_git_branch_and_network() {
    let dir = tempdir().unwrap();
    let config = AppConfig {
        database_path: dir.path().join("test.db"),
        ..Default::default()
    };
    let db = Database::new(&config).unwrap();

    let conn_prod = Connection::new(
        "api-prod".into(),
        "prod.example.com".into(),
        "root".into(),
        22,
    );
    let conn_dev = Connection::new(
        "api-dev".into(),
        "dev.example.com".into(),
        "root".into(),
        22,
    );
    db.add_connection(&conn_prod).unwrap();
    db.add_connection(&conn_dev).unwrap();

    for _ in 0..5 {
        let mut s_prod = Session::new(conn_prod.clone());
        s_prod.context = SessionContext {
            git_branch: Some("main".into()),
            network_context: Some("net:tailscale0".into()),
            local_weekday: Some(0),
            ..Default::default()
        };
        s_prod.mark_terminated(0);
        db.add_session(&s_prod).unwrap();

        let mut s_dev = Session::new(conn_dev.clone());
        s_dev.context = SessionContext {
            git_branch: Some("feat/new-ui".into()),
            network_context: Some("net:wg0".into()),
            local_weekday: Some(4),
            ..Default::default()
        };
        s_dev.mark_terminated(0);
        db.add_session(&s_dev).unwrap();
    }

    let preds_prod = db
        .predict(
            &RankContext {
                git_branch: Some("main".into()),
                network_context: Some("net:tailscale0".into()),
                ..Default::default()
            },
            10,
        )
        .unwrap();
    assert_eq!(preds_prod[0].connection.name, "api-prod");
    assert!(preds_prod[0].breakdown.branch.unwrap() > 1.0);
    assert!(preds_prod[0].breakdown.network.unwrap() > 1.0);

    let preds_dev = db
        .predict(
            &RankContext {
                git_branch: Some("feat/new-ui".into()),
                network_context: Some("net:wg0".into()),
                ..Default::default()
            },
            10,
        )
        .unwrap();
    assert_eq!(preds_dev[0].connection.name, "api-dev");
}

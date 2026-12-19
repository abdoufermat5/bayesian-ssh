use super::*;
use crate::services::ai::approval::serve_control;
use crate::services::ai::approval::tests::{broker, request, run_info, wait_pending};
use crate::services::ai::types::{AiEvent, ApprovalBroker, Tier};
use std::sync::Arc;
use tokio::sync::{broadcast, watch};

struct Server {
    _tmp: tempfile::TempDir,
    dir: PathBuf,
    broker: Arc<crate::services::ai::approval::LocalBroker>,
    events: broadcast::Sender<AiEvent>,
    stop: watch::Sender<bool>,
    handle: tokio::task::JoinHandle<Result<Option<String>>>,
}

async fn start() -> Server {
    let (tmp, b) = broker(30, None);
    let dir = tmp.path().join("ai");
    let sock = socket_path(&dir, "run1");
    let (events, _) = broadcast::channel(16);
    let (stop, stop_rx) = watch::channel(false);
    let handle = tokio::spawn(serve_control(
        sock.clone(),
        run_info(),
        b.clone(),
        events.clone(),
        stop_rx,
        Arc::new(|_: &str| Ok(())),
    ));
    for _ in 0..200 {
        if sock.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    Server {
        _tmp: tmp,
        dir,
        broker: b,
        events,
        stop,
        handle,
    }
}

#[tokio::test]
async fn round_trip_hello_pending_decide() {
    let s = start().await;
    let sock = socket_path(&s.dir, "run1");
    let mut c = ControlClient::connect(&sock, "test").await.unwrap();
    assert_eq!(c.hello.run_id, "run1");
    assert_eq!(c.hello.client, "test-client");
    assert_eq!(c.hello.on_behalf_of, "ana");
    assert_eq!(c.hello.hosts, vec!["web-1".to_string()]);
    assert!(c.pending().await.unwrap().is_empty());

    let b = s.broker.clone();
    let req = tokio::spawn(async move { b.request(request("q1", Tier::OutOfBand)).await });
    wait_pending(&s.broker, 1).await;
    // pushed without asking
    let pushed = c
        .recv_timeout(Duration::from_secs(5))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(pushed, ServerMsg::NewRequest { request } if request.request_id == "q1"));
    let pending = c.pending().await.unwrap();
    assert_eq!(pending.len(), 1);
    c.decide(
        "q1",
        ApprovalOutcome::Approved {
            by: "alice".into(),
            channel: "cli".into(),
            grant: None,
        },
    )
    .await
    .unwrap();
    let out = req.await.unwrap().unwrap();
    assert!(matches!(out, ApprovalOutcome::Approved { .. }));
    // deciding again is an error message, not a crash
    let err = c
        .decide(
            "q1",
            ApprovalOutcome::Denied {
                by: "a".into(),
                reason: None,
            },
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("no pending request"));

    s.stop.send(true).unwrap();
    assert_eq!(s.handle.await.unwrap().unwrap(), None);
}

#[tokio::test]
async fn two_clients_see_the_same_events() {
    let s = start().await;
    let sock = socket_path(&s.dir, "run1");
    let mut a = ControlClient::connect(&sock, "a").await.unwrap();
    let mut b = ControlClient::connect(&sock, "b").await.unwrap();
    a.subscribe().await.unwrap();
    b.subscribe().await.unwrap();
    let ev = AiEvent::RunEnded {
        run_id: "run1".into(),
        reason: "x".into(),
    };
    s.events.send(ev.clone()).unwrap();
    for c in [&mut a, &mut b] {
        match c
            .recv_timeout(Duration::from_secs(5))
            .await
            .unwrap()
            .unwrap()
        {
            ServerMsg::Event { event } => assert_eq!(event, ev),
            other => panic!("{other:?}"),
        }
    }
    s.stop.send(true).unwrap();
    s.handle.await.unwrap().unwrap();
}

#[tokio::test]
async fn hello_without_subscribe_is_not_an_event_subscriber() {
    let s = start().await;
    assert_eq!(s.events.receiver_count(), 0);
    let sock = socket_path(&s.dir, "run1");
    let _approve = ControlClient::connect(&sock, "bssh-cli").await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        s.events.receiver_count(),
        0,
        "a Hello-only control connection must not count as a desktop subscriber"
    );
    let mut desktop = ControlClient::connect(&sock, "bssh-desktop").await.unwrap();
    desktop.subscribe().await.unwrap();
    assert_eq!(s.events.receiver_count(), 1);
    s.stop.send(true).unwrap();
    s.handle.await.unwrap().unwrap();
}

#[tokio::test]
async fn unsubscribed_client_gets_no_events() {
    let s = start().await;
    let sock = socket_path(&s.dir, "run1");
    let mut c = ControlClient::connect(&sock, "a").await.unwrap();
    // Broadcast send fails when nobody has subscribed; that is the
    // unsubscribed case this test covers.
    let _ = s.events.send(AiEvent::RunEnded {
        run_id: "run1".into(),
        reason: "x".into(),
    });
    assert!(
        c.recv_timeout(Duration::from_millis(200))
            .await
            .unwrap()
            .is_none()
    );
    s.stop.send(true).unwrap();
    s.handle.await.unwrap().unwrap();
}

#[tokio::test]
async fn stop_message_ends_the_server_and_removes_the_socket() {
    let s = start().await;
    let sock = socket_path(&s.dir, "run1");
    let mut c = ControlClient::connect(&sock, "cli").await.unwrap();
    c.stop("user pressed stop").await.unwrap();
    let reason = s.handle.await.unwrap().unwrap();
    assert_eq!(reason.as_deref(), Some("user pressed stop"));
    assert!(!sock.exists(), "socket removed on exit");
}

#[tokio::test]
async fn socket_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let s = start().await;
    let sock = socket_path(&s.dir, "run1");
    let mode = std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let dmode = std::fs::metadata(runs_dir(&s.dir))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(dmode, 0o700);
    s.stop.send(true).unwrap();
    s.handle.await.unwrap().unwrap();
}

#[tokio::test]
async fn grants_list_and_revoke_over_the_socket() {
    use crate::services::ai::types::{Grant, ToolName};
    let s = start().await;
    s.broker
        .store()
        .add_grant(&Grant {
            grant_id: "g1".into(),
            run_id: Some("run1".into()),
            tool: ToolName::Service,
            hosts: "*".into(),
            target: None,
            expires_at: (chrono::Utc::now() + chrono::Duration::minutes(5)).to_rfc3339(),
        })
        .unwrap();
    let sock = socket_path(&s.dir, "run1");
    let mut c = ControlClient::connect(&sock, "cli").await.unwrap();
    assert_eq!(c.grants().await.unwrap().len(), 1);
    c.revoke_grant("g1").await.unwrap();
    assert!(c.grants().await.unwrap().is_empty());
    assert!(c.revoke_grant("g1").await.is_err());
    s.stop.send(true).unwrap();
    s.handle.await.unwrap().unwrap();
}

#[tokio::test]
async fn wrong_version_and_missing_hello_are_rejected() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let s = start().await;
    let sock = socket_path(&s.dir, "run1");

    let stream = tokio::net::UnixStream::connect(&sock).await.unwrap();
    let (rd, mut wr) = stream.into_split();
    wr.write_all(b"{\"type\":\"hello\",\"version\":999,\"client\":\"x\"}\n")
        .await
        .unwrap();
    let line = BufReader::new(rd)
        .lines()
        .next_line()
        .await
        .unwrap()
        .unwrap();
    assert!(line.contains("error") && line.contains("999"), "{line}");

    let stream = tokio::net::UnixStream::connect(&sock).await.unwrap();
    let (rd, mut wr) = stream.into_split();
    wr.write_all(b"{\"type\":\"list_pending\"}\n")
        .await
        .unwrap();
    let line = BufReader::new(rd)
        .lines()
        .next_line()
        .await
        .unwrap()
        .unwrap();
    assert!(line.contains("hello"), "{line}");

    s.stop.send(true).unwrap();
    s.handle.await.unwrap().unwrap();
}

#[tokio::test]
async fn connect_all_finds_live_runs_and_drops_stale_sockets() {
    let s = start().await;
    // A stale socket: bind then drop the listener, leaving the file.
    let stale = socket_path(&s.dir, "dead");
    {
        let l = std::os::unix::net::UnixListener::bind(&stale).unwrap();
        drop(l);
    }
    assert!(stale.exists());
    let clients = connect_all(&s.dir, "cli").await;
    assert_eq!(clients.len(), 1);
    assert_eq!(clients[0].hello.run_id, "run1");
    assert!(!stale.exists(), "stale socket cleaned up");
    s.stop.send(true).unwrap();
    s.handle.await.unwrap().unwrap();
}

#[test]
fn list_sockets_ignores_other_files_and_missing_dir() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(list_sockets(tmp.path()).is_empty());
    std::fs::create_dir_all(runs_dir(tmp.path())).unwrap();
    std::fs::write(runs_dir(tmp.path()).join("a.sock"), "").unwrap();
    std::fs::write(runs_dir(tmp.path()).join("b.txt"), "").unwrap();
    assert_eq!(list_sockets(tmp.path()).len(), 1);
}

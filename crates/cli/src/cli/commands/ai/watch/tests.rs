use super::events::{Msg, follow};
use super::tui::footer_text;
use crate::services::ai::approval::serve_control;
use crate::services::ai::approval::tests::{broker, request, run_info, wait_pending};
use crate::services::ai::control_client::ControlClient;
use crate::services::ai::control_client::socket_path;
use crate::services::ai::ipc::{ClientMsg, ServerMsg};
use crate::services::ai::types::ApprovalBroker;
use crate::services::ai::types::{AiEvent, ApprovalOutcome, Tier};
use crate::services::ai::ui::Style;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::sync::{broadcast, watch};

#[test]
fn footer_has_counts_left_and_keys_right() {
    let f = footer_text(&Style::plain(), 78, 1, 0);
    let (rule, status) = f.split_once("\r\n").unwrap();
    assert_eq!(rule.chars().count(), 78);
    assert!(status.starts_with("1 agent · 0 waiting"), "{status}");
    assert!(status.ends_with("q quit   r reads on/off   ⏎ last request"));
    assert_eq!(status.chars().count(), 78);
    assert!(footer_text(&Style::plain(), 78, 2, 1).contains("2 agents · 1 waiting"));
}

#[tokio::test]
async fn follow_relays_events_requests_and_decisions() {
    let (tmp, b) = broker(30, None);
    let dir = tmp.path().join("ai");
    let sock = socket_path(&dir, "run1");
    let (events, _) = broadcast::channel(16);
    let (stop, stop_rx) = watch::channel(false);
    let server = tokio::spawn(serve_control(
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
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let c = ControlClient::connect(&sock, "bssh-cli").await.unwrap();
    tokio::spawn(follow(c, cmd_rx, tx));

    // Give it time to subscribe, then produce an event and a request.
    tokio::time::sleep(Duration::from_millis(300)).await;
    events
        .send(AiEvent::RunEnded {
            run_id: "run1".into(),
            reason: "x".into(),
        })
        .unwrap();
    let b2 = b.clone();
    let req = tokio::spawn(async move { b2.request(request("q1", Tier::OutOfBand)).await });
    wait_pending(&b, 1).await;

    let mut got_event = false;
    let mut got_request = false;
    while !(got_event && got_request) {
        let m = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap();
        if let Msg::Server { msg, .. } = m {
            match *msg {
                ServerMsg::Event { .. } => got_event = true,
                ServerMsg::NewRequest { request } => {
                    assert_eq!(request.request_id, "q1");
                    got_request = true;
                }
                _ => {}
            }
        }
    }
    cmd_tx
        .send(ClientMsg::Decide {
            request_id: "q1".into(),
            outcome: ApprovalOutcome::Denied {
                by: "ana@cli".into(),
                reason: None,
            },
        })
        .unwrap();
    let out = req.await.unwrap().unwrap();
    assert!(matches!(out, ApprovalOutcome::Denied { .. }));
    stop.send(true).unwrap();
    let _ = server.await;
}

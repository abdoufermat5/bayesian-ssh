use super::*;

#[test]
fn readonly_default_timed_grant_and_instant_revoke_enforcement() {
    let bus = EventBus::new();
    let handle = PairClientHandle::new(bus);
    let peer_id = Uuid::new_v4();
    let now = Utc::now();

    assert_eq!(handle.revision(), 0);
    {
        let mut inner = handle.inner.lock().expect("lock");
        let (out, changed) = inner.handle_wire_message_status(
            PairWireMessage::PeerJoined {
                device_id: peer_id,
                display_name: "oncall-sre".into(),
                verified_pqc: true,
            },
            now,
        );
        assert!(out.is_none());
        assert!(changed);
        let rev_after_join = handle.revision();
        assert!(rev_after_join > 0);

        // TerminalOutput frames must NOT bump revision or trigger PairOpsUpdated.
        let (term_out, term_changed) = inner.handle_wire_message_status(
            PairWireMessage::TerminalOutput {
                data: b"hello\n".to_vec(),
            },
            now,
        );
        assert_eq!(term_out, Some(b"hello\n".to_vec()));
        assert!(!term_changed);
        assert_eq!(handle.revision(), rev_after_join);

        assert!(
            inner
                .handle_wire_message(
                    PairWireMessage::PeerInput {
                        device_id: peer_id,
                        data: b"ls\n".to_vec(),
                    },
                    now,
                )
                .is_none()
        );

        let expires = now + Duration::minutes(5);
        inner.handle_wire_message(
            PairWireMessage::GrantInput {
                device_id: peer_id,
                expires_at: expires,
            },
            now,
        );
        assert_eq!(
            inner.handle_wire_message(
                PairWireMessage::PeerInput {
                    device_id: peer_id,
                    data: b"whoami\n".to_vec(),
                },
                now + Duration::seconds(10),
            ),
            Some(b"whoami\n".to_vec())
        );
        assert!(
            inner
                .handle_wire_message(
                    PairWireMessage::PeerInput {
                        device_id: peer_id,
                        data: b"id\n".to_vec(),
                    },
                    expires + Duration::seconds(1),
                )
                .is_none()
        );

        inner.handle_wire_message(PairWireMessage::RevokeAllInput, now);
        assert!(!inner.can_peer_write_at(peer_id, now));
    }

    let peers = handle.peers();
    assert_eq!(peers.len(), 1);
    assert_eq!(peers[0].role, PeerRole::ReadOnly);
    assert!(handle.revision() > 1);
}

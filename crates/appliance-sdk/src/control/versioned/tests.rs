use super::*;
use std::os::unix::net::UnixListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

const REVISION: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn exchange<T>(request: &str, reply: &[u8], call: impl FnOnce(&ControlClient) -> T) -> T {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "appliance-sdk-{}-{}.sock",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let listener = UnixListener::bind(&path).unwrap();
    let client = ControlClient { path };
    let result = thread::scope(|scope| {
        let server = scope.spawn(|| {
            let (mut socket, _) = listener.accept().unwrap();
            let mut actual = String::new();
            socket.read_to_string(&mut actual).unwrap();
            assert_eq!(actual, request);
            socket.write_all(reply).unwrap();
        });
        let result = call(&client);
        server.join().unwrap();
        result
    });
    std::fs::remove_file(client.path).unwrap();
    result
}

#[test]
fn lifecycle_operations_decode_server_frames() {
    let reply = format!(
        "OK v1 {{\"revision\":\"{REVISION}\",\"entries\":[{{\"id\":\"worker\",\"kind\":\"service\",\"name\":\"worker\",\"desired\":\"enabled\",\"observed\":{{\"status\":\"pending\",\"detail\":\"disabled\"}}}}]}}\n"
    );
    let plan = exchange(
        "v1 lifecycle plan\n",
        reply.as_bytes(),
        ControlClient::lifecycle_plan,
    )
    .unwrap();
    assert_eq!(plan.revision, REVISION);
    assert_eq!(plan.entries[0].kind, LifecycleResourceKind::Service);
    assert_eq!(plan.entries[0].desired, LifecycleDesired::Enabled);
    assert_eq!(
        plan.entries[0].observed.status,
        LifecyclePlanStatus::Pending
    );

    let reply = format!(
        "OK v1 {{\"revision\":\"{REVISION}\",\"entries\":[{{\"id\":\"worker\",\"outcome\":\"blocked\",\"detail\":\"storage unavailable\"}}]}}\n"
    );
    let report = exchange(
        &format!("v1 lifecycle apply {REVISION}\n"),
        reply.as_bytes(),
        |client| client.lifecycle_apply(&plan.revision),
    )
    .unwrap();
    assert_eq!(report.entries[0].outcome, LifecycleOutcome::Blocked);

    let retry = exchange(
        "v1 lifecycle retry seed-db\n",
        b"OK v1 {\"id\":\"seed-db\",\"status\":\"retry-approved\"}\n",
        |client| client.lifecycle_retry("seed-db"),
    )
    .unwrap();
    assert_eq!(retry.status, LifecycleRetryStatus::RetryApproved);
}

#[test]
fn update_operations_distinguish_admission_from_completion() {
    assert_eq!(
        exchange(
            "v1 update stage Release_12\n",
            b"OK v1 accepted\n",
            |client| { client.update_stage("Release_12") }
        )
        .unwrap(),
        UpdateAccepted
    );
    exchange(
        "v1 update arm\n",
        b"OK v1 accepted\n",
        ControlClient::update_arm,
    )
    .unwrap();
    exchange(
        "v1 update discard\n",
        b"OK v1 accepted\n",
        ControlClient::update_discard,
    )
    .unwrap();

    let status = exchange(
        "v1 update status\n",
        concat!(
            r#"OK v1 {"running_slot":"A","trial":false,"busy":false,"slots":{"known_good":"A","data_schema":4,"highest_accepted":{"sequence":12,"system":"1.3.0","application":"2.1.0"},"pending":["B","Staged"]},"last":{"action":"arm","outcome":{"error":"device unavailable"}}}"#,
            "\n",
        ).as_bytes(),
        ControlClient::update_status,
    ).unwrap();
    assert!(!status.busy);
    let slots = status.slots.unwrap();
    assert_eq!(slots.pending, Some((UpdateSlot::B, UpdatePhase::Staged)));
    assert_eq!(slots.highest_accepted.system, semver::Version::new(1, 3, 0));
    let last = status.last.unwrap();
    assert_eq!(last.action, UpdateAction::Arm);
    assert_eq!(last.outcome.error.as_deref(), Some("device unavailable"));

    let status = exchange(
        "v1 update status\n",
        b"OK v1 {\"running_slot\":\"A\",\"trial\":false,\"busy\":true,\"slots\":null,\"last\":null}\n",
        ControlClient::update_status,
    ).unwrap();
    assert!(status.busy);
    assert_eq!(status.last, None);
    assert_eq!(status.slots, None);
}

#[test]
fn rejects_bad_identifiers_before_connecting() {
    let client = ControlClient {
        path: PathBuf::new(),
    };
    for revision in ["", "fake", &"A".repeat(64), &"a".repeat(65)] {
        assert!(matches!(
            client.lifecycle_apply(revision),
            Err(ControlError::InvalidInput(_))
        ));
    }
    for id in [
        "",
        "UPPER",
        "1first",
        "a--b",
        "end-",
        "space here",
        "a\nplan",
        &"a".repeat(64),
    ] {
        assert!(matches!(
            client.lifecycle_retry(id),
            Err(ControlError::InvalidInput(_))
        ));
    }
    for id in ["", "../bundle", "a/b", "é", "a\narm", &"a".repeat(65)] {
        assert!(matches!(
            client.update_stage(id),
            Err(ControlError::InvalidInput(_))
        ));
    }
}

#[test]
fn distinguishes_rejection_and_malformed_replies() {
    let rejected = exchange(
        "v1 update arm\n",
        b"ERR permission denied\n",
        ControlClient::update_arm,
    );
    assert!(
        matches!(rejected, Err(ControlError::Rejected(message)) if message == "permission denied")
    );
    for reply in [
        &b"OK v2 accepted\n"[..],
        b"OK v1 accepted",
        b"OK v1 accepted\nOK v1 accepted\n",
        b"OK v1 accepted\r\n",
        b"OK v1 accepted \n",
        b"OK v1 \xff\n",
        &vec![b'a'; MAX_FRAME as usize + 1],
    ] {
        let result = exchange("v1 update arm\n", reply, ControlClient::update_arm);
        assert!(matches!(result, Err(ControlError::InvalidReply(_))));
    }
    let missing_error = exchange(
        "v1 update status\n",
        b"OK v1 {\"running_slot\":\"A\",\"trial\":false,\"busy\":false,\"slots\":null,\"last\":{\"action\":\"arm\",\"outcome\":{}}}\n",
        ControlClient::update_status,
    );
    assert!(matches!(missing_error, Err(ControlError::Json(_))));
}

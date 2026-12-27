//! Pins the JSON both sides rely on.

use comail_protocol::blob::BlobId;
use comail_protocol::connect::*;
use comail_protocol::error::{ApiError, ErrorCode};
use comail_protocol::moving::*;
use comail_protocol::ops::*;
use comail_protocol::secret::Secret;
use comail_protocol::sync::SyncPage;
use serde_json::json;

#[test]
fn links_keep_the_fingerprint_or_fail() {
    let link = ConnectLink {
        kind: LinkKind::Setup,
        url: "https://192.168.1.5:8443".into(),
        server_id: Some("k3x9".into()),
        code: Secret::new("a&b=c"),
        fingerprint: Fingerprint::parse(&format!("{}CD", "AB:".repeat(31))),
    };
    assert!(link.fingerprint.is_some());
    assert_eq!(ConnectLink::parse(&link.to_link()), Ok(link.clone()));
    let broken = link.to_link().replace("fp=ab", "fp=zz");
    assert_eq!(ConnectLink::parse(&broken), Err(LinkError::BadFingerprint));
    let twice = format!("{}&server=https%3A%2F%2Fother", link.to_link());
    assert_eq!(ConnectLink::parse(&twice), Err(LinkError::NotALink));
    let newer = format!("{}&v=2", link.to_link());
    assert_eq!(ConnectLink::parse(&newer), Err(LinkError::NewerVersion));
    assert_eq!(
        ConnectLink::parse("https://example.org"),
        Err(LinkError::NotALink)
    );
}

#[test]
fn recovery_keys_survive_being_written_down() {
    let key = RecoveryKey::from_bytes(std::array::from_fn(|i| (i * 37 + 11) as u8));
    let text = key.to_text();
    assert_eq!(text.len(), 52 + 12);
    assert_eq!(RecoveryKey::parse(&text), Some(key.clone()));
    assert_eq!(
        RecoveryKey::parse(&text.to_lowercase().replace('-', " ")),
        Some(key)
    );
    // Nearly every wrong character is noticed.
    let (mut wrong_keys, mut noticed) = (0, 0);
    for (at, old) in text.char_indices().filter(|(_, c)| *c != '-') {
        for new in "0123456789ABCDEFGHJKMNPQRSTVWXYZ"
            .chars()
            .filter(|c| *c != old)
        {
            let mut wrong = text.clone();
            wrong.replace_range(at..at + 1, &new.to_string());
            wrong_keys += 1;
            noticed += u32::from(RecoveryKey::parse(&wrong).is_none());
        }
    }
    assert!(noticed * 100 > wrong_keys * 90, "{noticed} of {wrong_keys}");
    assert_eq!(RecoveryKey::parse(&text[..60]), None);
}

#[test]
fn secrets_do_not_print() {
    let reply = SetupReply {
        device: DeviceLogin {
            server_id: "k3x9".into(),
            server_key: "ab".repeat(32),
            device_id: "d".into(),
            login: "me".into(),
            token: Secret::new("tok-123"),
        },
        recovery_key: RecoveryKey::from_bytes([7; 32]),
    };
    let shown = format!("{reply:?}");
    assert!(!shown.contains("tok-123") && !shown.contains(&reply.recovery_key.to_text()));
    let sent = serde_json::to_value(&reply).unwrap();
    assert_eq!(sent["token"], "tok-123");
    assert_eq!(sent["recoveryKey"], reply.recovery_key.to_text());
    assert_eq!(serde_json::from_value::<SetupReply>(sent).unwrap(), reply);
}

#[test]
fn pages_and_results_ignore_what_they_do_not_know() {
    let page: SyncPage = serde_json::from_value(json!({
        "epoch": "e", "schema": 68, "next": 9, "more": false, "later": 1,
        "changes": [
            {"table": "labels", "key": [3], "seq": 8, "row": {"name": "Work"}},
            {"table": "message_labels", "key": [5, 3], "seq": 9}
        ]
    }))
    .unwrap();
    assert!(page.changes[0].row.is_some() && page.changes[1].row.is_none());

    let error: ApiError =
        serde_json::from_value(json!({"code": "from_the_future", "message": ""})).unwrap();
    assert_eq!(error.code, ErrorCode::Unknown);

    let result: OpResult = serde_json::from_value(json!({
        "id": "u", "status": "rejected", "seq": 4,
        "error": {"code": "draft_delivery_review", "message": "held"}
    }))
    .unwrap();
    assert!(
        result
            .error
            .is_some_and(|e| e.code == "draft_delivery_review")
    );
}

#[test]
fn blob_ids_are_never_paths() {
    assert!(BlobId::parse(&"a".repeat(64)).is_some());
    for bad in ["", "../../etc/passwd", &"A".repeat(64), &"a".repeat(63)] {
        assert!(BlobId::parse(bad).is_none());
        assert!(serde_json::from_value::<BlobId>(json!(bad)).is_err());
    }
}

#[test]
fn canonical_json_does_not_depend_on_key_order() {
    let a: serde_json::Value = serde_json::from_str(r#"{"b":{"y":1,"x":[2]},"a":null}"#).unwrap();
    assert_eq!(canonical(&a).unwrap(), br#"{"a":null,"b":{"x":[2],"y":1}}"#);
    let mark = Mark::Snoozed { wake_at: 5 };
    assert_eq!(
        serde_json::to_value(mark).unwrap(),
        json!({"kind": "snoozed", "wakeAt": 5})
    );
}

use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;
use chrono::Duration;

#[test]
fn feishu_hmac_sign_matches_standard_reference_vector() {
    // Known deterministic vector: key = "1700000000\ndemo-secret", msg = ""
    let sig = feishu_hmac_sign(1_700_000_000, "demo-secret");
    assert!(!sig.is_empty());
    assert_eq!(sig, feishu_hmac_sign(1_700_000_000, "demo-secret"));
    assert_ne!(sig, feishu_hmac_sign(1_700_000_001, "demo-secret"));

    // Verify independently via standard HmacSha256 calculation.
    let mut mac = HmacSha256::new_from_slice(b"1700000000\ndemo-secret").unwrap();
    mac.update(b"");
    let expected = BASE64.encode(mac.finalize().into_bytes());
    assert_eq!(sig, expected);
}

#[test]
fn wecom_utf8_truncation_respects_byte_limit_and_multibyte_boundaries() {
    // Mix 3-byte Chinese chars, 4-byte Emojis, and ASCII well beyond 4,096 bytes.
    let unit = "算力主线🚀🔥涨停梯队A123";
    let huge = unit.repeat(400);
    assert!(huge.len() > 8000);

    let truncated = truncate_utf8_bytes(&huge, WECOM_MARKDOWN_MAX_BYTES);
    assert!(truncated.len() <= WECOM_MARKDOWN_MAX_BYTES);
    assert!(truncated.ends_with("...(内容过长已截断)"));
    // Also test tight edge budgets (1..=32 bytes) to confirm zero panics on any split offset.
    for lim in 1..=32 {
        let t = truncate_utf8_bytes(unit, lim);
        assert!(t.len() <= lim);
    }
}

#[test]
fn webhook_hmac_signature_is_sha256_prefixed_hex() {
    let sig = webhook_hmac_signature("secret-key", 1_700_000_000, br#"{"ok":true}"#);
    assert!(sig.starts_with("sha256="));
    assert_eq!(sig.len(), 7 + 64);
    assert_eq!(
        sig,
        webhook_hmac_signature("secret-key", 1_700_000_000, br#"{"ok":true}"#)
    );
}

#[test]
fn guard_state_enforces_cooldown_once_keys_and_explicit_false_edge_reset() {
    let mut guard = NotificationGuardState::new();
    let t0 = DateTime::parse_from_rfc3339("2026-12-23T13:00:00Z")
        .unwrap()
        .with_timezone(&Utc);

    let news = NotificationEvent::HighAuthorityCatalyst {
        public_id: "cls-999".into(),
        authority_tier: "T2·部委/监管/龙头官方".into(),
        published_at_shanghai: "2026-12-23 19:30".into(),
        title: "部委印发算力发展细则".into(),
        themes: vec!["华为昇腾".into()],
        stocks: vec!["000158.SZ 常山北明".into()],
        objective_reason: "正式政策文件".into(),
    };
    assert!(guard.should_dispatch(&news, t0, 1800));
    guard.record_dispatched(&news, t0);
    // Same public_id suppressed forever even after cooldown expires.
    assert!(!guard.should_dispatch(&news, t0 + Duration::hours(2), 1800));
    assert_eq!(guard.suppressed_count, 1);

    // Cooldown test on edge-triggered anomaly alert (no once_key).
    let alert = NotificationEvent::AnomalyRedlineAlert {
        report_date: NaiveDate::from_ymd_opt(2026, 12, 23).unwrap(),
        security_id: "000158.SZ".into(),
        security_name: "常山北明".into(),
        streak_days: 5,
        anomaly_status: "imminent".into(),
        dev_10d: Some(0.92),
        dev_30d: Some(1.1),
        next_day_headroom: Some(0.06),
        primary_theme: Some("华为昇腾".into()),
    };
    assert!(guard.should_dispatch(&alert, t0, 1800));
    guard.record_dispatched(&alert, t0);
    assert!(!guard.should_dispatch(&alert, t0 + Duration::seconds(600), 1800));
    assert!(guard.should_dispatch(&alert, t0 + Duration::seconds(1801), 1800));

    // Edge trigger + explicit false reset test (RFC-0010 §4.2).
    let s1: HashSet<String> = ["000158.SZ".to_string()].into_iter().collect();
    let rising1 = guard.sync_edge_states("anomaly_redline_alert", &s1);
    assert_eq!(rising1, vec!["000158.SZ"]);
    assert_eq!(
        guard.edge_state("anomaly_redline_alert", "000158.SZ"),
        Some(true)
    );

    // Still active -> no re-trigger.
    let rising2 = guard.sync_edge_states("anomaly_redline_alert", &s1);
    assert!(rising2.is_empty());

    // Exits list -> explicitly reset to Some(false) (NOT removed).
    let empty: HashSet<String> = HashSet::new();
    let rising3 = guard.sync_edge_states("anomaly_redline_alert", &empty);
    assert!(rising3.is_empty());
    assert_eq!(
        guard.edge_state("anomaly_redline_alert", "000158.SZ"),
        Some(false)
    );

    // Re-enters list -> triggers rising edge again!
    let rising4 = guard.sync_edge_states("anomaly_redline_alert", &s1);
    assert_eq!(rising4, vec!["000158.SZ"]);
}

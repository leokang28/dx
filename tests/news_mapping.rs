use dx::{
    domain::{
        record::Payload,
        time::{Mode, availability},
    },
    infrastructure::news_source::*,
};
fn row() -> serde_json::Value {
    serde_json::json!({"id":1,"public_id":"TEST.source-row","source":"TEST.provider","source_item_id":"TEST.item","title":"Synthetic adapter contract fixture","content":"Synthetic original body","source_url":null,"published_at":"2020-01-01T09:00:00+08:00","source_modified_at":"2026-01-01T09:00:00+08:00","created_at":"2026-01-01T09:01:00+08:00","updated_at":"2026-01-01T09:02:00+08:00","content_hash":"upstream-hash-not-assumed-to-define-version","change_sequence":5,"first_sequence":1})
}
#[test]
fn final_article_uses_declared_publication_without_backdating_local_capture() {
    let observed_at = "2026-01-02T00:00:00Z".parse().unwrap();
    let a = normalize_current(&row().to_string(), observed_at).unwrap();
    let b = normalize_current(&row().to_string(), observed_at).unwrap();
    assert_eq!(a.source_revision_key, b.source_revision_key);
    assert_eq!(a.raw_payload.text, row().to_string());
    assert_eq!(a.parser_version, "news-final-row-v2");
    assert_eq!(
        availability(Mode::HistoricalPublic, &a.times, 300)
            .unwrap()
            .at,
        Some("2020-01-01T01:05:00Z".parse().unwrap())
    );
    assert_eq!(
        availability(Mode::StrictLive, &a.times, 0).unwrap().at,
        Some(a.times.ingested_at)
    );
    assert!(a.source_order.is_none());
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&a.raw_payload.text).unwrap()["change_sequence"],
        5
    );
    assert!(a.times.version_first_seen_at.trusted().is_none());
    let Payload::News(news) = &a.fact else {
        panic!("news")
    };
    assert_eq!(
        news.original_published_at.trusted(),
        a.times.version_published_at.trusted()
    );
    assert_eq!(
        a.times.version_published_at.trusted(),
        Some("2020-01-01T01:00:00Z".parse().unwrap())
    );
    let mut empty = row();
    empty["content"] = " ".into();
    let empty = normalize_current(&empty.to_string(), observed_at).unwrap();
    let Payload::News(news) = empty.fact else {
        panic!("news")
    };
    assert!(news.title_only);
    assert!(news.body.is_none());
    assert!(news.url_missing_reason.is_some());
}

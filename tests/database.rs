use chrono::Utc;
use dx::{
    domain::market_catalog::ConceptMemberInfo,
    infrastructure::{database::MIGRATOR, store::PgStore},
};
use sqlx::PgPool;

#[sqlx::test(migrations = "./migrations")]
async fn lean_schema_has_exact_four_native_tables_and_repeatable_migrations(pool: PgPool) {
    // Re-running migrations must be a clean no-op.
    MIGRATOR.run(&pool).await.unwrap();

    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT tablename FROM pg_tables
         WHERE schemaname = 'public' AND tablename <> '_sqlx_migrations'
         ORDER BY tablename",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        tables,
        vec![
            "cls_concept_board",
            "daily_brief",
            "news_enrichment",
            "schema_identity",
        ]
    );

    let (family, version): (String, String) =
        sqlx::query_as("SELECT schema_family, schema_version FROM schema_identity WHERE singleton")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(family, "dx-v2");
    assert_eq!(version, "3.0.0");

    PgStore::new(pool).ready().await.unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn daily_brief_forbids_update_and_delete(pool: PgPool) {
    let id = uuid::Uuid::new_v4();
    let hash = "a".repeat(64);
    sqlx::query(
        "INSERT INTO daily_brief (
            id, report_date, market_session_date, is_trading_day, as_of, as_of_shanghai,
            revision_key, brief_version, brief_json, content_hash
         ) VALUES (
            $1, '2026-12-08', '2026-12-08', true, now(), '2026-12-08 21:00:00',
            'rev-1', 'dx-daily-brief-v1', '{}'::jsonb, $2
         )",
    )
    .bind(id)
    .bind(&hash)
    .execute(&pool)
    .await
    .unwrap();

    let upd = sqlx::query("UPDATE daily_brief SET top_concept = 'mutated' WHERE id = $1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(
        upd.as_database_error().and_then(|e| e.code()).as_deref(),
        Some("55000")
    );

    let del = sqlx::query("DELETE FROM daily_brief WHERE id = $1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(
        del.as_database_error().and_then(|e| e.code()).as_deref(),
        Some("55000")
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn cls_concept_board_upsert_is_idempotent(pool: PgPool) {
    let store = PgStore::new(pool.clone());
    let members = vec![
        ConceptMemberInfo {
            code: "000158.SZ".into(),
            name: "常山北明".into(),
            is_core: true,
            weight: 100,
            assoc_desc: "华为昇腾生态核心合作伙伴".into(),
        },
        ConceptMemberInfo {
            code: "002261.SZ".into(),
            name: "拓维信息".into(),
            is_core: true,
            weight: 95,
            assoc_desc: "昇腾服务器整机与鸿蒙生态".into(),
        },
        ConceptMemberInfo {
            code: "600410.SH".into(),
            name: "华胜天成".into(),
            is_core: false,
            weight: 60,
            assoc_desc: "智算中心算力集成".into(),
        },
    ];
    let now = Utc::now();
    store
        .upsert_cls_concept_board("cls82534", "华为昇腾", true, &members, now)
        .await
        .unwrap();
    store
        .upsert_cls_concept_board("cls82534", "华为昇腾", true, &members, now)
        .await
        .unwrap();

    let (cnt, core_cnt): (i64, i32) = sqlx::query_as(
        "SELECT count(*), max(core_count) FROM cls_concept_board WHERE board_code = 'cls82534'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(cnt, 1);
    assert_eq!(core_cnt, 2);

    // Round 2: remove 600410.SH, add 300496.SZ -> member_count counts only active entries,
    // removed member keeps removed_at timestamp, retained member preserves original first_seen_at.
    let later = now + chrono::Duration::days(5);
    let members_v2 = vec![
        ConceptMemberInfo {
            code: "000158.SZ".into(),
            name: "常山北明".into(),
            is_core: true,
            weight: 100,
            assoc_desc: "华为昇腾生态核心合作伙伴".into(),
        },
        ConceptMemberInfo {
            code: "300496.SZ".into(),
            name: "中科创达".into(),
            is_core: true,
            weight: 85,
            assoc_desc: "端侧AI协同".into(),
        },
    ];
    store
        .upsert_cls_concept_board("cls82534", "华为昇腾", true, &members_v2, later)
        .await
        .unwrap();

    let (active_cnt, active_core, raw_members): (i32, i32, serde_json::Value) = sqlx::query_as(
        "SELECT member_count, core_count, members FROM cls_concept_board WHERE board_code = 'cls82534'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(active_cnt, 2);
    assert_eq!(active_core, 2);
    let stored: Vec<dx::domain::market_catalog::StoredConceptMember> =
        serde_json::from_value(raw_members).unwrap();
    assert_eq!(stored.len(), 4);
    let dropped = stored.iter().find(|m| m.info.code == "600410.SH").unwrap();
    assert_eq!(dropped.removed_at, Some(later));
    assert_eq!(dropped.first_seen_at, Some(now));
    let retained = stored.iter().find(|m| m.info.code == "000158.SZ").unwrap();
    assert_eq!(retained.first_seen_at, Some(now));
    assert_eq!(retained.last_seen_at, Some(later));
    assert_eq!(retained.removed_at, None);
}

#[sqlx::test(migrations = "./migrations")]
async fn concepts_import_file_validates_and_upserts_idempotently(pool: PgPool) {
    let store = PgStore::new(pool.clone());
    let tmp_path =
        std::env::temp_dir().join(format!("dx-concepts-import-{}.json", uuid::Uuid::new_v4()));
    let payload = r#"{
        "contract_version": "dx-concept-contract-v1",
        "captured_at": "2026-12-23T13:00:00Z",
        "boards": [
            {
                "board_code": "cls90001",
                "board_name": "测试导入概念",
                "is_thematic_concept": true,
                "members": [
                    {"code": "000001.SZ", "name": "平安银行", "is_core": true, "weight": 95, "assoc_desc": "核心"},
                    {"code": "000001.sz", "name": "平安银行", "is_core": false, "weight": 80, "assoc_desc": "重复"},
                    {"code": "600519.SH", "name": "贵州茅台", "is_core": false, "weight": 70, "assoc_desc": "联动"}
                ]
            }
        ]
    }"#;
    std::fs::write(&tmp_path, payload).unwrap();
    let report = store.import_concepts_file(&tmp_path).await.unwrap();
    let _ = std::fs::remove_file(&tmp_path);

    assert_eq!(report.boards_processed, 1);
    assert_eq!(report.total_active_members, 2);
    assert_eq!(report.total_core_members, 1);
    assert_eq!(report.duplicate_members_deduped, 1);

    let (cnt, core_cnt): (i32, i32) = sqlx::query_as(
        "SELECT member_count, core_count FROM cls_concept_board WHERE board_code = 'cls90001'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(cnt, 2);
    assert_eq!(core_cnt, 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn normalized_brief_storage_roundtrips_with_exact_content_hash(pool: PgPool) {
    use chrono::NaiveDate;
    use dx::domain::daily_brief::{
        DAILY_BRIEF_VERSION, DailyLinkageBrief, LinkageQuadrants, MarketPulse, compute_brief_hash,
    };

    let store = PgStore::new(pool.clone());
    let d = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
    let mut brief = DailyLinkageBrief {
        version: DAILY_BRIEF_VERSION.into(),
        report_date: d,
        market_session_date: d,
        is_trading_day: true,
        as_of: Utc::now(),
        as_of_shanghai: "2026-12-23 21:00:00".into(),
        total_news_scanned: 10,
        daytime_news_total: 6,
        evening_news_total: 4,
        market_pulse: MarketPulse {
            traded_stocks: 5000,
            up_count: 3000,
            down_count: 1800,
            flat_count: 200,
            limit_up_approx_count: 60,
            limit_down_approx_count: 5,
            strong_5pct_count: 150,
            weak_5pct_count: 30,
            equal_weight_mean_ret: Some(0.01),
            median_ret: Some(0.008),
            total_amount_billion_cny: 1500.0,
            major_indices: vec![],
        },
        sentiment: None,
        quadrants: LinkageQuadrants {
            resonance_leaders: vec![],
            pure_capital_movers: vec![],
            news_silent_or_fade: vec![],
            evening_watch: vec![],
        },
        mainline_families: vec![],
        emerging_clues: vec![],
        concept_catalog_updated_at: None,
        top_hot_concepts: vec![],
        top_strong_concepts: vec![],
        top_weak_concepts: vec![],
        all_sw_industries: vec![],
        evening_buzz_concepts: vec![],
        silent_news_concepts: vec![],
        summary_bullets: vec!["归一化落盘验证".into()],
        disclosures: vec![],
        content_hash: String::new(),
    };
    brief.content_hash = compute_brief_hash(&brief).unwrap();

    // Persist in normalized `boards_by_code` envelope format and read back via `get_daily_brief`.
    store
        .persist_daily_brief_with_mode(&brief, true)
        .await
        .unwrap();
    let raw_has_dict: bool = sqlx::query_scalar(
        "SELECT (brief_json ? 'boards_by_code') FROM daily_brief WHERE report_date = $1",
    )
    .bind(d)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(raw_has_dict);

    let loaded = store.get_daily_brief(Some(d)).await.unwrap();
    assert_eq!(loaded.content_hash, brief.content_hash);
    assert_eq!(loaded.summary_bullets, brief.summary_bullets);
}

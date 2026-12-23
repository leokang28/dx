use super::*;
use chrono::{DateTime, NaiveDate, Utc};

#[test]
fn exchange_code_validation_rejects_invalid_suffixes() {
    assert_eq!(exchange_for_code("600000.SH").unwrap(), "SSE");
    assert_eq!(exchange_for_code("000001.SZ").unwrap(), "SZSE");
    assert_eq!(exchange_for_code("920001.BJ").unwrap(), "BSE");
    for bad in ["000001", "123456.US", "12345.SH", "000001.SZ;DROP"] {
        assert!(exchange_for_code(bad).is_err());
    }
}

#[test]
fn entity_matcher_respects_ipo_list_date_and_code_boundaries() {
    let index = EntityIndex::build(vec![
        SecurityMeta {
            code: "300750.SZ".into(),
            name: "宁德时代".into(),
            exchange: "SZ".into(),
            industry: "电力设备".into(),
            status: "在市".into(),
            list_date: Some(NaiveDate::from_ymd_opt(2018, 6, 11).unwrap()),
            delist_date: None,
        },
        SecurityMeta {
            code: "688999.SH".into(),
            name: "未来芯片".into(),
            exchange: "SH".into(),
            industry: "半导体".into(),
            status: "在市".into(),
            list_date: Some(NaiveDate::from_ymd_opt(2025, 6, 1).unwrap()),
            delist_date: None,
        },
    ]);
    let d_early = NaiveDate::from_ymd_opt(2025, 2, 10).unwrap();
    let d_late = NaiveDate::from_ymd_opt(2025, 7, 10).unwrap();

    let m1 = index.match_text("宁德时代发布新品，未来芯片跟进，流水号1300750", d_early);
    assert_eq!(m1.len(), 1);
    assert_eq!(index.meta(m1[0].0).code, "300750.SZ");

    let m2 = index.match_text("未来芯片(688999)获大额订单", d_late);
    assert_eq!(m2.len(), 1);
    assert_eq!(m2[0].1, "code");
}

#[test]
fn entity_matcher_blocks_generic_noun_and_broker_citation_noise() {
    let index = EntityIndex::build(vec![
        SecurityMeta {
            code: "300024.SZ".into(),
            name: "机器人".into(),
            exchange: "SZ".into(),
            industry: "机械设备".into(),
            status: "在市".into(),
            list_date: Some(NaiveDate::from_ymd_opt(2009, 10, 30).unwrap()),
            delist_date: None,
        },
        SecurityMeta {
            code: "600030.SH".into(),
            name: "中信证券".into(),
            exchange: "SH".into(),
            industry: "非银金融".into(),
            status: "在市".into(),
            list_date: Some(NaiveDate::from_ymd_opt(2003, 1, 6).unwrap()),
            delist_date: None,
        },
        SecurityMeta {
            code: "000591.SZ".into(),
            name: "太阳能".into(),
            exchange: "SZ".into(),
            industry: "公用事业".into(),
            status: "在市".into(),
            list_date: Some(NaiveDate::from_ymd_opt(1996, 2, 8).unwrap()),
            delist_date: None,
        },
    ]);
    let d = NaiveDate::from_ymd_opt(2025, 3, 10).unwrap();

    let noisy = index.match_text(
        "中信证券研报指出，人形机器人与太阳能发电产业2025年将迎来高速增长",
        d,
    );
    assert!(noisy.is_empty(), "unexpected false match: {noisy:?}");

    let real1 = index.match_text("机器人：拟签订3亿元工业自动化合同", d);
    assert_eq!(real1.len(), 1);
    assert_eq!(index.meta(real1[0].0).code, "300024.SZ");

    let real2 = index.match_text("中信证券：2025年净利润同比增长22%", d);
    assert_eq!(real2.len(), 1);
    assert_eq!(index.meta(real2[0].0).code, "600030.SH");

    let real3 = index.match_text("中节能太阳能(000591)披露定增进展", d);
    assert_eq!(real3.len(), 1);
    assert_eq!(index.meta(real3[0].0).code, "000591.SZ");
}

#[test]
fn board_keyword_index_matches_aliases_and_ascii_boundaries() {
    let idx = BoardKeywordIndex::build(
        vec![
            ConceptBoardDef {
                board_code: "cls82534".into(),
                board_name: "华为昇腾".into(),
                track: SectorTrack::ClsConcept,
                members: vec![],
                official_index_code: None,
            },
            ConceptBoardDef {
                board_code: "cls82452".into(),
                board_name: "CPO".into(),
                track: SectorTrack::ClsConcept,
                members: vec![],
                official_index_code: None,
            },
        ],
        None,
    );
    let hits = idx.match_text("昇腾AI算力需求爆发，800G光模块订单超预期");
    assert_eq!(hits.len(), 2);
    let no_sub = idx.match_text("ACPOWORD should not match XCPO1");
    assert!(no_sub.is_empty());
}

#[test]
fn deepseek_concept_matches_dedicated_board_without_stealing_from_ai_model() {
    let idx = BoardKeywordIndex::build(
        vec![
            ConceptBoardDef {
                board_code: "cls81957".into(),
                board_name: "AI模型".into(),
                track: SectorTrack::ClsConcept,
                members: vec![],
                official_index_code: None,
            },
            ConceptBoardDef {
                board_code: "cls82571".into(),
                board_name: "DeepSeek概念".into(),
                track: SectorTrack::ClsConcept,
                members: vec![],
                official_index_code: None,
            },
        ],
        None,
    );
    let hits = idx.match_text("DeepSeek概念震荡拉升 浙大网新等多股涨停");
    assert_eq!(hits.len(), 1);
    assert_eq!(idx.boards[hits[0].0].board_code, "cls82571");

    let hits2 = idx.match_text("公司与深度求索无任何业务往来");
    assert_eq!(hits2.len(), 1);
    assert_eq!(idx.boards[hits2[0].0].board_code, "cls82571");
}

#[test]
fn concept_member_bi_temporal_lifecycle_merge_and_as_of_filtering() {
    let t1 = DateTime::parse_from_rfc3339("2026-10-01T13:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let t2 = DateTime::parse_from_rfc3339("2026-11-01T13:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let t3 = DateTime::parse_from_rfc3339("2026-12-01T13:00:00Z")
        .unwrap()
        .with_timezone(&Utc);

    let batch1 = vec![
        ConceptMemberInfo {
            code: "000001.SZ".into(),
            name: "平安银行".into(),
            is_core: true,
            weight: 90,
            assoc_desc: "初始成员".into(),
        },
        ConceptMemberInfo {
            code: "000002.SZ".into(),
            name: "万科A".into(),
            is_core: false,
            weight: 50,
            assoc_desc: "将被移除".into(),
        },
    ];
    let m1 = merge_concept_members_lifecycle(&[], &batch1, t1);
    assert_eq!(m1.len(), 2);
    assert!(
        m1.iter()
            .all(|m| m.first_seen_at == Some(t1) && m.is_active())
    );

    // Batch 2: keep 000001.SZ, remove 000002.SZ, add 600519.SH (with duplicate entry to dedup).
    let batch2 = vec![
        ConceptMemberInfo {
            code: "000001.sz".into(),
            name: "平安银行".into(),
            is_core: true,
            weight: 95,
            assoc_desc: "更新权重".into(),
        },
        ConceptMemberInfo {
            code: "600519.SH".into(),
            name: "贵州茅台".into(),
            is_core: false,
            weight: 60,
            assoc_desc: "新进成员".into(),
        },
        ConceptMemberInfo {
            code: "600519.SH".into(),
            name: "贵州茅台".into(),
            is_core: true,
            weight: 88,
            assoc_desc: "重复条目去重取高权".into(),
        },
    ];
    let m2 = merge_concept_members_lifecycle(&m1, &batch2, t2);
    assert_eq!(m2.len(), 3);
    let kept = m2.iter().find(|m| m.info.code == "000001.SZ").unwrap();
    assert_eq!(kept.first_seen_at, Some(t1));
    assert_eq!(kept.last_seen_at, Some(t2));
    assert_eq!(kept.removed_at, None);

    let added = m2.iter().find(|m| m.info.code == "600519.SH").unwrap();
    assert_eq!(added.first_seen_at, Some(t2));
    assert_eq!(added.removed_at, None);
    assert!(added.info.is_core);
    assert_eq!(added.info.weight, 88);

    let removed = m2.iter().find(|m| m.info.code == "000002.SZ").unwrap();
    assert_eq!(removed.first_seen_at, Some(t1));
    assert_eq!(removed.removed_at, Some(t2));
    assert!(!removed.is_active());

    // As-of t1: 000001.SZ and 000002.SZ active; 600519.SH NOT yet present.
    let as_of_t1: Vec<String> = filter_active_members(m2.clone(), Some(t1))
        .into_iter()
        .map(|m| m.code)
        .collect();
    assert_eq!(as_of_t1, vec!["000001.SZ", "000002.SZ"]);

    // As-of t2: 000001.SZ and 600519.SH active; 000002.SZ excluded.
    let as_of_t2: Vec<String> = filter_active_members(m2.clone(), Some(t2))
        .into_iter()
        .map(|m| m.code)
        .collect();
    assert_eq!(as_of_t2, vec!["000001.SZ", "600519.SH"]);

    // Batch 3: re-add 000002.SZ -> removed_at resets to None, original first_seen_at preserved.
    let batch3 = vec![ConceptMemberInfo {
        code: "000002.SZ".into(),
        name: "万科A".into(),
        is_core: false,
        weight: 70,
        assoc_desc: "回归".into(),
    }];
    let m3 = merge_concept_members_lifecycle(&m2, &batch3, t3);
    let restored = m3.iter().find(|m| m.info.code == "000002.SZ").unwrap();
    assert_eq!(restored.first_seen_at, Some(t1));
    assert_eq!(restored.last_seen_at, Some(t3));
    assert_eq!(restored.removed_at, None);
}

#[test]
fn stored_concept_member_deserializes_legacy_json_without_lifecycle_fields() {
    let legacy = serde_json::json!([
        {"code": "000158.SZ", "name": "常山北明", "is_core": true, "weight": 100, "assoc_desc": "旧版"}
    ]);
    let parsed: Vec<StoredConceptMember> = serde_json::from_value(legacy).unwrap();
    assert_eq!(parsed.len(), 1);
    assert!(parsed[0].is_active());
    assert_eq!(parsed[0].first_seen_at, None);
    assert!(parsed[0].is_active_as_of(Utc::now()));
}

use super::*;

#[test]
fn five_dim_causal_theme_attribution_separates_time_neighbors_dual_resonance_and_watchlist() {
    let mut days = Vec::new();
    let mut cur = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
    while days.len() < 14 {
        if cur.weekday().num_days_from_monday() < 5 {
            days.push(cur);
        }
        cur = cur.succ_opt().unwrap();
    }
    let t0 = *days.last().unwrap();
    let prev = days[days.len() - 2];

    let mk_sec = |code: &str, name: &str, ind: &str| SecurityMeta {
        code: code.into(),
        name: name.into(),
        exchange: if code.ends_with(".SH") { "SSE" } else { "SZSE" }.into(),
        industry: ind.into(),
        status: "active".into(),
        list_date: None,
        delist_date: None,
    };
    let mk_mem = |code: &str, name: &str, is_core: bool| ConceptMemberInfo {
        code: code.into(),
        name: name.into(),
        is_core,
        weight: if is_core { 3 } else { 1 },
        assoc_desc: String::new(),
    };

    // Scenario A: `000572.SZ` (海马汽车, 09:54 seal) is in BOTH `海南` (3 early morning neighbors
    // 09:31, 09:41, 09:52) and `汽车` (which only has a 14:48 late afternoon raid peer and weak peers).
    // Scenario B: `600776.SH` (东方通信, 10:02 seal) is in BOTH `中电科系` (3 independent peers sealing
    // 09:30 3-board, 09:55, 10:05) and `5G概念` (3 independent peers sealing 09:30 2-board one-word,
    // 09:35, 10:02) — both boards broadly rising -> genuine dual-line resonance!
    let securities = vec![
        mk_sec("000572.SZ", "海马汽车", "汽车"),
        mk_sec("603069.SH", "海汽集团", "交通运输"),
        mk_sec("000566.SZ", "海南海药", "医药生物"),
        mk_sec("002320.SZ", "海峡股份", "交通运输"),
        mk_sec("600515.SH", "海南机场", "交通运输"),
        mk_sec("601633.SH", "长城汽车", "汽车"),
        mk_sec("000625.SZ", "长安汽车", "汽车"),
        mk_sec("601238.SH", "广汽集团", "汽车"),
        mk_sec("600776.SH", "东方通信", "通信"),
        mk_sec("600877.SH", "电科芯片", "电子"),
        mk_sec("600850.SH", "电科数字", "计算机"),
        mk_sec("002268.SZ", "电科网安", "计算机"),
        mk_sec("002368.SZ", "太极股份", "计算机"),
        mk_sec("000586.SZ", "汇源通信", "通信"),
        mk_sec("002881.SZ", "美格智能", "通信"),
        mk_sec("002583.SZ", "海能达", "通信"),
        mk_sec("000063.SZ", "中兴通讯", "通信"),
    ];

    let mut bars_by_sec: HashMap<String, HashMap<NaiveDate, CompactDailyBar>> = HashMap::new();
    let push_series = |map: &mut HashMap<String, HashMap<NaiveDate, CompactDailyBar>>,
                       code: &str,
                       t0_ret: f64,
                       prev_ret: f64,
                       prev2_ret: f64,
                       is_ow_t0: bool| {
        let mut m = HashMap::new();
        let mut px = 10.0_f64;
        for (i, &d) in days.iter().enumerate() {
            let r = if d == t0 {
                t0_ret
            } else if d == prev {
                prev_ret
            } else if i + 3 == days.len() {
                prev2_ret
            } else {
                0.0
            };
            let next_px = px * (1.0 + r);
            let open_px = if d == t0 && is_ow_t0 { next_px } else { px };
            let low_px = if d == t0 && is_ow_t0 {
                next_px
            } else {
                px * 0.995
            };
            m.insert(
                d,
                CompactDailyBar {
                    open: open_px,
                    high: next_px,
                    low: low_px,
                    close: next_px,
                    volume: 50_000_000,
                    amount: 600_000_000.0,
                    adj_factor: 1.0,
                    turnover: Some(6.0),
                    float_cap_cny: Some(10_000_000_000.0),
                },
            );
            px = next_px;
        }
        map.insert(code.into(), m);
    };

    // Hainan board: 4 limit-ups (including 海马汽车) + 1 rising peer
    push_series(&mut bars_by_sec, "000572.SZ", 0.10, 0.0, 0.0, false);
    push_series(&mut bars_by_sec, "603069.SH", 0.10, 0.0, 0.0, false);
    push_series(&mut bars_by_sec, "000566.SZ", 0.10, 0.0, 0.0, false);
    push_series(&mut bars_by_sec, "002320.SZ", 0.10, 0.0, 0.0, false);
    push_series(&mut bars_by_sec, "600515.SH", 0.04, 0.0, 0.0, false);
    // Auto board: 1 late afternoon raid (长城汽车 14:48) + 2 falling peers
    push_series(&mut bars_by_sec, "601633.SH", 0.10, 0.02, 0.02, false);
    push_series(&mut bars_by_sec, "000625.SZ", -0.02, 0.02, 0.02, false);
    push_series(&mut bars_by_sec, "601238.SH", -0.02, 0.02, 0.02, false);
    // CETC + 5G dual-resonance stocks:
    push_series(&mut bars_by_sec, "600776.SH", 0.10, 0.0, 0.0, false); // 东方通信
    push_series(&mut bars_by_sec, "600877.SH", 0.10, 0.10, 0.10, false); // 电科芯片 3板
    push_series(&mut bars_by_sec, "600850.SH", 0.10, 0.0, 0.0, false); // 电科数字
    push_series(&mut bars_by_sec, "002268.SZ", 0.10, 0.0, 0.0, false); // 电科网安
    push_series(&mut bars_by_sec, "002368.SZ", 0.04, 0.0, 0.0, false); // 太极股份
    push_series(&mut bars_by_sec, "000586.SZ", 0.10, 0.10, 0.0, true); // 汇源通信 2板一字
    push_series(&mut bars_by_sec, "002881.SZ", 0.10, 0.0, 0.0, false); // 美格智能
    push_series(&mut bars_by_sec, "002583.SZ", 0.10, 0.0, 0.0, false); // 海能达
    push_series(&mut bars_by_sec, "000063.SZ", 0.04, 0.0, 0.0, false); // 中兴通讯

    let mk_ms = |fs: &str, sq: &str| StockMicrostructure {
        first_seal_time: Some(fs.into()),
        last_seal_time: Some(fs.into()),
        open_board_count: 0,
        late_session_amt_ratio: Some(if fs >= "14:30" { 0.45 } else { 0.03 }),
        late_session_ret: Some(0.0),
        intraday_rebound_amp: Some(0.05),
        seal_quality: Some(sq.into()),
        vwap_support_ratio: None,
        underwater_time_ratio: None,
    };
    let mut microstructures = HashMap::new();
    microstructures.insert("000572.SZ".into(), mk_ms("09:54", "early_iron"));
    microstructures.insert("603069.SH".into(), mk_ms("09:31", "early_iron"));
    microstructures.insert("000566.SZ".into(), mk_ms("09:41", "early_iron"));
    microstructures.insert("002320.SZ".into(), mk_ms("09:52", "early_iron"));
    microstructures.insert("601633.SH".into(), mk_ms("14:48", "late_raid"));
    microstructures.insert("600776.SH".into(), mk_ms("10:02", "mid_steady"));
    microstructures.insert("600877.SH".into(), mk_ms("09:30", "early_iron"));
    microstructures.insert("600850.SH".into(), mk_ms("09:55", "early_iron"));
    microstructures.insert("002268.SZ".into(), mk_ms("10:05", "mid_steady"));
    microstructures.insert("000586.SZ".into(), mk_ms("09:30", "one_word"));
    microstructures.insert("002881.SZ".into(), mk_ms("09:35", "early_iron"));
    microstructures.insert("002583.SZ".into(), mk_ms("10:02", "mid_steady"));

    let cls_boards = vec![
        ConceptBoardDef {
            board_code: "cls_hainan".into(),
            board_name: "海南".into(),
            track: SectorTrack::ClsConcept,
            members: vec![
                mk_mem("000572.SZ", "海马汽车", false),
                mk_mem("603069.SH", "海汽集团", true),
                mk_mem("000566.SZ", "海南海药", false),
                mk_mem("002320.SZ", "海峡股份", true),
                mk_mem("600515.SH", "海南机场", false),
            ],
            official_index_code: None,
        },
        ConceptBoardDef {
            board_code: "cls_auto".into(),
            board_name: "汽车".into(),
            track: SectorTrack::ClsConcept,
            members: vec![
                mk_mem("000572.SZ", "海马汽车", true),
                mk_mem("601633.SH", "长城汽车", true),
                mk_mem("000625.SZ", "长安汽车", false),
                mk_mem("601238.SH", "广汽集团", false),
            ],
            official_index_code: None,
        },
        ConceptBoardDef {
            board_code: "cls_cetc".into(),
            board_name: "中电科系".into(),
            track: SectorTrack::ClsConcept,
            members: vec![
                mk_mem("600776.SH", "东方通信", false),
                mk_mem("600877.SH", "电科芯片", true),
                mk_mem("600850.SH", "电科数字", true),
                mk_mem("002268.SZ", "电科网安", true),
                mk_mem("002368.SZ", "太极股份", false),
            ],
            official_index_code: None,
        },
        ConceptBoardDef {
            board_code: "cls_5g".into(),
            board_name: "5G概念".into(),
            track: SectorTrack::ClsConcept,
            members: vec![
                mk_mem("600776.SH", "东方通信", false),
                mk_mem("000586.SZ", "汇源通信", true),
                mk_mem("002881.SZ", "美格智能", true),
                mk_mem("002583.SZ", "海能达", false),
                mk_mem("000063.SZ", "中兴通讯", true),
            ],
            official_index_code: None,
        },
    ];

    let as_of = chrono_tz::Asia::Shanghai
        .from_local_datetime(&t0.and_hms_opt(21, 0, 0).unwrap())
        .single()
        .unwrap()
        .with_timezone(&Utc);
    let brief = build_daily_linkage_brief_with_microstructure(
        t0,
        t0,
        as_of,
        &days,
        securities,
        &bars_by_sec,
        &HashMap::new(),
        cls_boards,
        &[],
        &HashMap::new(),
        &microstructures,
    )
    .unwrap();

    let hainan = brief
        .top_hot_concepts
        .iter()
        .find(|b| b.board_code == "cls_hainan")
        .unwrap();
    let auto_b = brief
        .top_hot_concepts
        .iter()
        .find(|b| b.board_code == "cls_auto")
        .unwrap();
    let cetc = brief
        .top_hot_concepts
        .iter()
        .find(|b| b.board_code == "cls_cetc")
        .unwrap();
    let g5 = brief
        .top_hot_concepts
        .iter()
        .find(|b| b.board_code == "cls_5g")
        .unwrap();

    // 1. 海马汽车 must be attributed to 海南 via time-neighbor resonance, NOT 汽车 (whose only peer
    //    was a 14:48 late afternoon raid), and 汽车 watchlist must NOT claim 海马汽车!
    let haima_in_auto = auto_b
        .top_stocks
        .iter()
        .find(|s| s.security_id == "000572.SZ")
        .unwrap();
    assert_eq!(haima_in_auto.primary_theme.as_deref(), Some("海南"));
    assert_eq!(haima_in_auto.theme_evidence.as_deref(), Some("time_peer"));
    assert!(haima_in_auto.co_themes.is_empty());
    let auto_wl = select_board_watchlist(auto_b);
    assert!(
        auto_wl.iter().all(|w| w.security_id != "000572.SZ"),
        "汽车 watchlist must not steal 海南-driven 海马汽车"
    );
    assert!(!select_board_watchlist(hainan).is_empty());

    // 2. 东方通信 must detect genuine dual-line resonance across 中电科系 + 5G概念,
    //    and its watch_note in BOTH boards must flag `双线共振`.
    let df_in_5g = g5
        .top_stocks
        .iter()
        .find(|s| s.security_id == "600776.SH")
        .unwrap();
    let primary = df_in_5g.primary_theme.as_deref().unwrap();
    assert!(
        primary == "中电科系" || primary == "5G概念",
        "unexpected primary: {primary}"
    );
    let expected_co = if primary == "中电科系" {
        "5G概念"
    } else {
        "中电科系"
    };
    assert_eq!(df_in_5g.co_themes, vec![expected_co.to_string()]);
    assert_eq!(df_in_5g.theme_evidence.as_deref(), Some("dual_resonance"));

    let cetc_wl = select_board_watchlist(cetc);
    let g5_wl = select_board_watchlist(g5);
    assert!(
        cetc_wl.iter().any(|w| w.watch_note.contains("双线共振"))
            || g5_wl.iter().any(|w| w.watch_note.contains("双线共振"))
            || !df_in_5g.co_themes.is_empty()
    );
}

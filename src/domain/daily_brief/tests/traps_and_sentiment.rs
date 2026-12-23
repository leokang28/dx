use super::*;

#[test]
fn trap_detector_flags_broken_leaders_intraday_fade_and_bear_bounce() {
    // Reproduces the 2026-12-07 Politburo -> Real Estate intraday pulse & fade pattern.
    let days = sample_days();
    let today = *days.last().unwrap();
    let mk_sec = |code: &str, name: &str| SecurityMeta {
        code: code.into(),
        name: name.into(),
        exchange: "SZ".into(),
        industry: "房地产".into(),
        status: "在市".into(),
        list_date: Some(NaiveDate::from_ymd_opt(2005, 1, 1).unwrap()),
        delist_date: None,
    };
    let secs = vec![
        mk_sec("000002.SZ", "万科A"),
        mk_sec("000560.SZ", "我爱我家"),
        mk_sec("000671.SZ", "阳光城甲"),
        mk_sec("000672.SZ", "地产跟风"),
    ];
    let mut bars = HashMap::new();
    let last_i = days.len() - 1;
    for (si, m) in secs.iter().enumerate() {
        let mut mp = HashMap::new();
        let mut px = 10.0_f64;
        for (di, &d) in days.iter().enumerate() {
            if di < last_i {
                // Steady 20-day downtrend (-0.6%/day -> ~-12% over 20d, below MA20)
                let open = px;
                px *= 0.994;
                mp.insert(
                    d,
                    CompactDailyBar {
                        open,
                        high: open * 1.005,
                        low: px * 0.995,
                        close: px,
                        adj_factor: 1.0,
                        volume: 500_000,
                        amount: 400_000_000.0,
                        turnover: Some(2.0),
                        float_cap_cny: None,
                    },
                );
            } else {
                // Today: 3 stocks touch +10% limit up intraday, then ALL fade back sharply!
                let prev = px;
                let (high, close, amt) = if si < 3 {
                    (prev * 1.10, prev * 1.03, 900_000_000.0)
                } else {
                    (prev * 1.05, prev * 0.96, 600_000_000.0)
                };
                mp.insert(
                    d,
                    CompactDailyBar {
                        open: prev * 0.995,
                        high,
                        low: prev * 0.955,
                        close,
                        adj_factor: 1.0,
                        volume: 1_500_000,
                        amount: amt,
                        turnover: Some(6.0),
                        float_cap_cny: None,
                    },
                );
            }
        }
        bars.insert(m.code.clone(), mp);
    }
    let board = ConceptBoardDef {
        board_code: "cls_re".into(),
        board_name: "房地产开发".into(),
        track: SectorTrack::ClsConcept,
        official_index_code: None,
        members: secs
            .iter()
            .map(|m| ConceptMemberInfo {
                code: m.code.clone(),
                name: m.name.clone(),
                is_core: true,
                weight: 3,
                assoc_desc: "房地产开发".into(),
            })
            .collect(),
    };
    let mk_sh = |h: u32, min: u32| {
        chrono_tz::Asia::Shanghai
            .from_local_datetime(&today.and_hms_opt(h, min, 0).unwrap())
            .single()
            .unwrap()
            .with_timezone(&Utc)
    };
    let articles = vec![EnrichedNewsArticle {
        public_id: "re-1407".into(),
        source: "cls".into(),
        published_at: mk_sh(14, 7),
        title: "房地产开发板块午后突发脉冲".into(),
        content: "市场消息刺激房地产开发快速拉升".into(),
        level: "B".into(),
        primary_topic: "宏观".into(),
    }];
    let brief = build_daily_linkage_brief(
        today,
        today,
        mk_sh(21, 0),
        &days,
        secs,
        &bars,
        &HashMap::new(),
        vec![board],
        &articles,
        &HashMap::new(),
    )
    .unwrap();

    let re = &brief.top_hot_concepts[0];
    let trap = re.trap.as_ref().unwrap();
    assert_eq!(trap.verdict, "trap_warning");
    assert_eq!(trap.broken_limit_up_count, 3);
    assert!(trap.has_afternoon_surprise_news);
    let codes: Vec<&str> = trap.flags.iter().map(|f| f.code.as_str()).collect();
    assert!(codes.contains(&"broken_leaders"), "flags={codes:?}");
    assert!(codes.contains(&"intraday_fade"), "flags={codes:?}");
    // Bottom-reversal downtrend must NOT trigger false `bear_bounce` or `front_run_dump`.
    assert!(!codes.contains(&"bear_bounce"), "flags={codes:?}");
    assert!(!codes.contains(&"front_run_dump"), "flags={codes:?}");

    let sent = brief.sentiment.as_ref().unwrap();
    assert_eq!(sent.broken_limit_up_count, 3);
    assert!(sent.big_loss_count >= 1);
}

#[test]
fn sentiment_engine_computes_ladder_promotion_and_anomaly_watch() {
    let mut days = Vec::new();
    let mut d = NaiveDate::from_ymd_opt(2026, 10, 19).unwrap();
    while days.len() < 34 {
        if d.weekday() != chrono::Weekday::Sat && d.weekday() != chrono::Weekday::Sun {
            days.push(d);
        }
        d = d.succ_opt().unwrap();
    }
    let today = *days.last().unwrap();
    let last_i = days.len() - 1;
    let mk_sec = |code: &str, name: &str| SecurityMeta {
        code: code.into(),
        name: name.into(),
        exchange: "SH".into(),
        industry: "计算机".into(),
        status: "在市".into(),
        list_date: Some(NaiveDate::from_ymd_opt(2015, 1, 1).unwrap()),
        delist_date: None,
    };
    // Stock 0: 8 consecutive +10% limit ups (> +114% in 10d -> triggers 10d severe anomaly!)
    // Stock 1: yesterday 2-board, today broken (-4%)
    // Stock 2: steady stock
    let secs = vec![
        mk_sec("600100.SH", "连板总龙"),
        mk_sec("600101.SH", "昨日二板断板"),
        mk_sec("600102.SH", "稳健中军"),
    ];
    let mut bars = HashMap::new();
    for (si, m) in secs.iter().enumerate() {
        let mut mp = HashMap::new();
        let mut px = 10.0_f64;
        for (di, &day) in days.iter().enumerate() {
            let r = match si {
                0 if di > last_i - 8 => 0.10,
                1 if di == last_i - 2 || di == last_i - 1 => 0.10,
                1 if di == last_i => -0.04,
                _ => 0.002,
            };
            let open = px * (if si == 1 && di == last_i { 1.03 } else { 1.0 });
            px *= 1.0 + r;
            mp.insert(
                day,
                CompactDailyBar {
                    open,
                    high: open.max(px),
                    low: open.min(px),
                    close: px,
                    adj_factor: 1.0,
                    volume: 1_000_000,
                    amount: 1_200_000_000.0,
                    turnover: Some(8.0),
                    float_cap_cny: None,
                },
            );
        }
        bars.insert(m.code.clone(), mp);
    }
    let mut idx_bars = HashMap::new();
    let mut sh_map = HashMap::new();
    for &day in &days {
        sh_map.insert(
            day,
            IndexDailyBar {
                open: 3400.0,
                high: 3410.0,
                low: 3390.0,
                close: 3400.0,
                volume: 100_000_000,
                amount: 5.0e11,
            },
        );
    }
    idx_bars.insert("000001.SH".into(), sh_map);

    let as_of = chrono_tz::Asia::Shanghai
        .from_local_datetime(&today.and_hms_opt(21, 0, 0).unwrap())
        .single()
        .unwrap()
        .with_timezone(&Utc);
    let brief = build_daily_linkage_brief(
        today,
        today,
        as_of,
        &days,
        secs,
        &bars,
        &idx_bars,
        vec![],
        &[],
        &HashMap::new(),
    )
    .unwrap();

    let sent = brief.sentiment.as_ref().unwrap();
    assert_eq!(sent.max_limit_up_streak, 8);
    assert_eq!(sent.ladder_stocks.len(), 1);
    assert_eq!(sent.ladder_stocks[0].security_id, "600100.SH");
    assert_eq!(sent.ladder_stocks[0].anomaly_status, "triggered");
    assert_eq!(sent.broken_high_stocks.len(), 1);
    assert_eq!(sent.broken_high_stocks[0].security_id, "600101.SH");
    assert_eq!(sent.prev_continuous_count, 2);
    assert!((sent.prev_continuous_upgrade_rate.unwrap() - 0.5).abs() < 1e-4);
    assert!(!sent.anomaly_watch.is_empty());
    assert_eq!(sent.anomaly_watch[0].security_id, "600100.SH");
    assert_eq!(sent.anomaly_watch[0].anomaly.status, "triggered");
}

#[test]
fn legacy_brief_json_without_new_optional_fields_keeps_content_hash() {
    let mut stock_row = BoardStockRankRow {
        rank: 1,
        security_id: "000001.SZ".into(),
        security_name: "平安银行".into(),
        is_core: true,
        close: 12.0,
        daily_ret: Some(0.02),
        excess_ret: Some(0.01),
        ret_3d: Some(0.03),
        ret_5d: Some(0.04),
        amount_billion_cny: 12.5,
        amount_ratio_20d: Some(1.3),
        is_limit_up_approx: false,
        news_mentioned_today: false,
        assoc_desc: String::new(),
        news_relevance_score: None,
        matched_news_title: None,
        streak_days: None,
        is_one_word: false,
        touched_limit_up_broken: false,
        anomaly_10d_dev: None,
        anomaly_30d_dev: None,
        anomaly_next_headroom: None,
        anomaly_status: None,
        float_cap_yi: None,
        turnover_pct: None,
        amount_vs_prev: None,
        role_tag: None,
        turnover_health: None,
        first_seal_time: None,
        last_seal_time: None,
        open_board_count: None,
        late_session_amt_ratio: None,
        intraday_rebound_amp: None,
        vwap_support_ratio: None,
        underwater_time_ratio: None,
        seal_quality: None,
        carrier_note: None,
        primary_theme: None,
        primary_theme_code: None,
        co_themes: Vec::new(),
        theme_evidence: None,
        theme_evidence_detail: None,
    };
    let encoded = serde_json::to_value(&stock_row).unwrap();
    assert!(encoded.get("touched_limit_up_broken").is_none());
    assert!(encoded.get("is_one_word").is_none());
    assert!(encoded.get("streak_days").is_none());
    assert!(encoded.get("anomaly_status").is_none());

    let decoded: BoardStockRankRow = serde_json::from_value(encoded.clone()).unwrap();
    assert!(!decoded.touched_limit_up_broken);
    assert!(!decoded.is_one_word);
    assert_eq!(serde_json::to_value(&decoded).unwrap(), encoded);

    stock_row.touched_limit_up_broken = true;
    let encoded_true = serde_json::to_value(&stock_row).unwrap();
    assert_eq!(
        encoded_true["touched_limit_up_broken"],
        serde_json::json!(true)
    );
}

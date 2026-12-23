use super::*;

#[test]
fn phase1_evening_authority_weighting_and_cross_day_policy_backing() {
    let days = sample_days();
    let today = *days.last().unwrap();
    let mk_sec = |code: &str, name: &str| SecurityMeta {
        code: code.into(),
        name: name.into(),
        exchange: "SZ".into(),
        industry: "电力设备".into(),
        status: "在市".into(),
        list_date: Some(NaiveDate::from_ymd_opt(2015, 1, 1).unwrap()),
        delist_date: None,
    };
    let secs = vec![
        mk_sec("000001.SZ", "养老甲"),
        mk_sec("000002.SZ", "养老乙"),
        mk_sec("000003.SZ", "养老丙"),
        mk_sec("000004.SZ", "汽车甲"),
        mk_sec("000005.SZ", "汽车乙"),
        mk_sec("000006.SZ", "汽车丙"),
        mk_sec("000007.SZ", "固态甲"),
        mk_sec("000008.SZ", "固态乙"),
        mk_sec("000009.SZ", "固态丙"),
        mk_sec("000010.SZ", "量子甲"),
        mk_sec("000011.SZ", "量子乙"),
        mk_sec("000012.SZ", "量子丙"),
    ];
    let mut bars = HashMap::new();
    for m in &secs {
        let mut mp = HashMap::new();
        let mut px = 10.0_f64;
        for (idx, &d) in days.iter().enumerate() {
            let is_last = idx + 1 == days.len();
            let close = if is_last { px * 1.015 } else { px };
            mp.insert(
                d,
                CompactDailyBar {
                    open: px,
                    high: close * 1.01,
                    low: px * 0.99,
                    close,
                    adj_factor: 1.0,
                    volume: 1_000_000,
                    amount: 500_000_000.0,
                    turnover: Some(3.0),
                    float_cap_cny: None,
                },
            );
            px = close;
        }
        bars.insert(m.code.clone(), mp);
    }
    let mk_mem = |m: &SecurityMeta| ConceptMemberInfo {
        code: m.code.clone(),
        name: m.name.clone(),
        is_core: true,
        weight: 2,
        assoc_desc: "核心".into(),
    };
    let boards = vec![
        ConceptBoardDef {
            board_code: "cls_elderly".into(),
            board_name: "养老".into(),
            track: SectorTrack::ClsConcept,
            official_index_code: None,
            members: secs[0..3].iter().map(mk_mem).collect(),
        },
        ConceptBoardDef {
            board_code: "cls_auto".into(),
            board_name: "汽车".into(),
            track: SectorTrack::ClsConcept,
            official_index_code: None,
            members: secs[3..6].iter().map(mk_mem).collect(),
        },
        ConceptBoardDef {
            board_code: "cls_solid".into(),
            board_name: "固态电池".into(),
            track: SectorTrack::ClsConcept,
            official_index_code: None,
            members: secs[6..9].iter().map(mk_mem).collect(),
        },
        ConceptBoardDef {
            board_code: "cls_quantum".into(),
            board_name: "量子科技".into(),
            track: SectorTrack::ClsConcept,
            official_index_code: None,
            members: secs[9..12].iter().map(mk_mem).collect(),
        },
    ];

    let mk_sh = |d: NaiveDate, h: u32, m: u32| {
        chrono_tz::Asia::Shanghai
            .from_local_datetime(&d.and_hms_opt(h, m, 0).unwrap())
            .single()
            .unwrap()
            .with_timezone(&Utc)
    };
    let as_of = mk_sh(today, 21, 0);
    let articles = vec![
        // T1 top-level policy for 养老 (1 evening B wire -> weight ~6.25!)
        EnrichedNewsArticle {
            public_id: "nws_t1".into(),
            source: "cls".into(),
            published_at: mk_sh(today, 18, 11),
            title: "中央经济工作会议：提高劳动报酬和居民收入“两个比重”，支持养老服务消费".into(),
            content: "扩大养老服务供给。".into(),
            level: "B".into(),
            primary_topic: "宏观".into(),
        },
        // T2 national standard for 固态电池 (1 evening B wire -> weight ~3.75)
        EnrichedNewsArticle {
            public_id: "nws_t2".into(),
            source: "cls".into(),
            published_at: mk_sh(today, 19, 9),
            title: "固态锂电池安全技术规范国标启动会召开 固态电池测试标准成焦点".into(),
            content: "宁德时代、比亚迪等参会。".into(),
            level: "B".into(),
            primary_topic: "行业动态".into(),
        },
        // 2 evening B wires for 汽车: omnibus digest (0.2) + clarification (0.5) -> total < 0.7!
        EnrichedNewsArticle {
            public_id: "nws_auto_digest".into(),
            source: "cls".into(),
            published_at: mk_sh(today, 20, 5),
            title: "12月10日周四《新闻联播》要闻15条".into(),
            content: "提到汽车产业消费。".into(),
            level: "B".into(),
            primary_topic: "宏观".into(),
        },
        EnrichedNewsArticle {
            public_id: "nws_auto_clar".into(),
            source: "cls".into(),
            published_at: mk_sh(today, 17, 40),
            title: "3连板银宝山新：汽车飞机制造业务非公司主营业务 订单金额极小".into(),
            content: "风险提示。".into(),
            level: "B".into(),
            primary_topic: "公司".into(),
        },
        // Clarification only for 量子科技: MUST remain positive (>0) and tagged, NOT zeroed!
        EnrichedNewsArticle {
            public_id: "nws_q_clar".into(),
            source: "cls".into(),
            published_at: mk_sh(today, 18, 38),
            title: "2连板设计总院：量子科技与主营业务无直接关联".into(),
            content: "澄清公告。".into(),
            level: "C".into(),
            primary_topic: "公司".into(),
        },
    ];

    // Historical T1 structural policy record 3 trading days prior strictly < prev_close_start
    // for 固态电池 -> must create positive decayed cross-day policy backing (`T1顶层·D+3`).
    let d_minus_3 = days[days.len() - 4];
    let hist_pub = mk_sh(d_minus_3, 10, 30);
    let hist_sig = classify_news_signal(
        "国务院常务会议：部署固态电池“十五五”产业发展规划",
        "",
        "A",
        "cls",
    );
    let mut enrichments = HashMap::new();
    enrichments.insert(
        "hist_t1".to_string(),
        NewsEnrichmentRecord {
            version: "dx-news-enrichment-v1".into(),
            public_id: "hist_t1".into(),
            source: "cls".into(),
            published_at: hist_pub,
            level: "A".into(),
            primary_topic: "宏观".into(),
            title: "国务院常务会议：部署固态电池“十五五”产业发展规划".into(),
            rule_version: "dx-news-enrichment-v1".into(),
            semantic_provider: None,
            theme_links: vec![crate::domain::news_enrichment::EnrichedThemeLink {
                board_code: "cls_solid".into(),
                board_name: "固态电池".into(),
                match_method: MatchMethod::ExactRule,
                relevance_score: None,
                matched_evidence: "固态电池".into(),
            }],
            stock_links: Vec::new(),
            signal: Some(hist_sig),
            enriched_at: hist_pub,
            content_hash: "0".repeat(64),
        },
    );

    let brief = build_daily_linkage_brief(
        today,
        today,
        as_of,
        &days,
        secs,
        &bars,
        &HashMap::new(),
        boards,
        &articles,
        &enrichments,
    )
    .unwrap();

    // Evening buzz MUST rank: 养老 (T1=6.25) > 固态电池 (T2=3.75) > 汽车 (Digest+Clar ~0.63) > 量子科技 (Clar=0.5)!
    let ev_names: Vec<&str> = brief
        .evening_buzz_concepts
        .iter()
        .map(|b| b.board_name.as_str())
        .collect();
    assert_eq!(ev_names, vec!["养老", "固态电池", "汽车", "量子科技"]);

    // Clarification-only 量子科技 is NOT zeroed and carries observational clarification_count=1.
    let quantum = &brief.evening_buzz_concepts[3];
    assert!(quantum.evening_catalyst_weight.unwrap() >= 0.49);
    assert_eq!(quantum.clarification_count, 1);

    // Cross-day policy backing attaches cleanly to 固态电池 with exact trading-day distance D+3.
    let solid = &brief.evening_buzz_concepts[1];
    assert_eq!(solid.policy_backing_label.as_deref(), Some("T1顶层·D+3"));
    assert!(solid.policy_backing_score.unwrap() > 3.0);

    // Inside 汽车, non-digest clarification sorts ahead of omnibus Xinwen Lianbo digest.
    let auto_b = &brief.evening_buzz_concepts[2];
    assert_eq!(
        auto_b.latest_news[0].authority_tier,
        Some(AuthorityTier::T4)
    );
    assert_eq!(
        auto_b.latest_news[1].authority_tier,
        Some(AuthorityTier::Digest)
    );
}

#[test]
fn p0_2_and_p1_1_echelon_sort_microstructure_and_late_raid_detection() {
    let mut days = Vec::new();
    let mut cur = NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
    while days.len() < 16 {
        if cur.weekday().num_days_from_monday() < 5 {
            days.push(cur);
        }
        cur += chrono::Duration::days(1);
    }
    let today = *days.last().unwrap();

    let mk_sec = |code: &str, name: &str, ind: &str| SecurityMeta {
        code: code.into(),
        name: name.into(),
        exchange: if code.ends_with(".SH") { "SH" } else { "SZ" }.into(),
        industry: ind.into(),
        status: "在市".into(),
        list_date: Some(NaiveDate::from_ymd_opt(2015, 1, 1).unwrap()),
        delist_date: None,
    };
    let secs = vec![
        mk_sec("000721.SZ", "空间五板", "社会服务"),
        mk_sec("300501.SZ", "弹性二十", "社会服务"),
        mk_sec("600111.SH", "尾盘首板", "社会服务"),
        mk_sec("600222.SH", "容量中军", "社会服务"),
        mk_sec("002333.SZ", "纯尾盘甲", "电子"),
        mk_sec("002334.SZ", "纯尾盘乙", "电子"),
        mk_sec("002335.SZ", "纯尾盘丙", "电子"),
    ];

    let mut bars: HashMap<String, HashMap<NaiveDate, CompactDailyBar>> = HashMap::new();
    for m in &secs {
        let mut mp = HashMap::new();
        let mut px = 10.0_f64;
        for (idx, &d) in days.iter().enumerate() {
            let is_last = idx + 1 == days.len();
            let (ret, amt, float_cap, turn) = if m.code == "000721.SZ" && idx >= days.len() - 5 {
                (0.0999, 1.5e9, 8.0e9, 18.0)
            } else if m.code == "300501.SZ" && is_last {
                (0.2000, 1.2e9, 6.0e9, 20.0)
            } else if m.code == "600111.SH" && is_last {
                // Slightly higher floating-point return (10.04%) than 5-board leader (9.99%)!
                (0.1004, 0.35e9, 3.0e9, 12.0)
            } else if m.code == "600222.SH" && is_last {
                (0.0650, 4.0e9, 28.0e9, 14.0)
            } else if (m.code == "002333.SZ" || m.code == "002334.SZ") && is_last {
                (0.1000, 0.6e9, 5.0e9, 11.0)
            } else {
                (0.0050, 0.3e9, 5.0e9, 3.5)
            };
            let close = px * (1.0 + ret);
            mp.insert(
                d,
                CompactDailyBar {
                    open: px,
                    high: close,
                    low: px * 0.99,
                    close,
                    adj_factor: 1.0,
                    volume: 1_000_000,
                    amount: amt,
                    turnover: Some(turn),
                    float_cap_cny: Some(float_cap),
                },
            );
            px = close;
        }
        bars.insert(m.code.clone(), mp);
    }

    let mk_mem = |m: &SecurityMeta| ConceptMemberInfo {
        code: m.code.clone(),
        name: m.name.clone(),
        is_core: true,
        weight: 10,
        assoc_desc: "核心".into(),
    };
    let boards = vec![
        ConceptBoardDef {
            board_code: "cls_echelon".into(),
            board_name: "梯队主线".into(),
            track: SectorTrack::ClsConcept,
            official_index_code: None,
            members: secs[0..4].iter().map(mk_mem).collect(),
        },
        ConceptBoardDef {
            board_code: "cls_late".into(),
            board_name: "尾盘脉冲".into(),
            track: SectorTrack::ClsConcept,
            official_index_code: None,
            members: secs[4..7].iter().map(mk_mem).collect(),
        },
    ];

    let mut micros: HashMap<String, StockMicrostructure> = HashMap::new();
    micros.insert(
        "000721.SZ".into(),
        StockMicrostructure {
            first_seal_time: Some("09:30".into()),
            last_seal_time: Some("09:30".into()),
            open_board_count: 0,
            late_session_amt_ratio: Some(0.05),
            late_session_ret: Some(0.0),
            intraday_rebound_amp: Some(0.01),
            seal_quality: Some("早盘硬封".into()),
            vwap_support_ratio: None,
            underwater_time_ratio: None,
        },
    );
    micros.insert(
        "300501.SZ".into(),
        StockMicrostructure {
            first_seal_time: Some("10:05".into()),
            last_seal_time: Some("10:05".into()),
            open_board_count: 0,
            late_session_amt_ratio: Some(0.08),
            late_session_ret: Some(0.0),
            intraday_rebound_amp: Some(0.04),
            seal_quality: Some("早盘硬封".into()),
            vwap_support_ratio: None,
            underwater_time_ratio: None,
        },
    );
    for code in ["600111.SH", "002333.SZ", "002334.SZ"] {
        micros.insert(
            code.into(),
            StockMicrostructure {
                first_seal_time: Some("14:38".into()),
                last_seal_time: Some("14:38".into()),
                open_board_count: 0,
                late_session_amt_ratio: Some(0.55),
                late_session_ret: Some(0.06),
                intraday_rebound_amp: Some(0.08),
                seal_quality: Some("尾盘偷袭".into()),
                vwap_support_ratio: None,
                underwater_time_ratio: None,
            },
        );
    }

    let as_of = chrono_tz::Asia::Shanghai
        .from_local_datetime(&today.and_hms_opt(21, 0, 0).unwrap())
        .single()
        .unwrap()
        .with_timezone(&Utc);
    let brief = build_daily_linkage_brief_with_microstructure(
        today,
        today,
        as_of,
        &days,
        secs,
        &bars,
        &HashMap::new(),
        boards,
        &[],
        &HashMap::new(),
        &micros,
    )
    .unwrap();

    let ech = brief
        .top_hot_concepts
        .iter()
        .find(|b| b.board_code == "cls_echelon")
        .unwrap();
    let ranked_ids: Vec<&str> = ech
        .top_stocks
        .iter()
        .map(|s| s.security_id.as_str())
        .collect();
    // 5-board 9.99% (09:30) MUST rank #1 ahead of 20cm (10:05), 10.04% 1-board (14:38), and non-LU big-cap!
    assert_eq!(
        ranked_ids,
        vec!["000721.SZ", "300501.SZ", "600111.SH", "600222.SH"]
    );
    assert_eq!(ech.top_stocks[0].role_tag.as_deref(), Some("空间龙"));
    assert_eq!(ech.top_stocks[0].first_seal_time.as_deref(), Some("09:30"));
    assert_eq!(ech.top_stocks[1].role_tag.as_deref(), Some("弹性先锋"));
    assert_eq!(ech.top_stocks[2].role_tag.as_deref(), Some("尾盘偷袭"));
    assert_eq!(ech.top_stocks[3].role_tag.as_deref(), Some("容量中军"));
    assert!(
        ech.ignition_leaders
            .first()
            .is_some_and(|s| s.contains("空间五板") && s.contains("09:30"))
    );

    let late_b = brief
        .top_hot_concepts
        .iter()
        .find(|b| b.board_code == "cls_late")
        .unwrap();
    let late_trap = late_b.trap.as_ref().unwrap();
    assert!(late_trap.flags.iter().any(|f| f.code == "late_raid_pulse"));
}

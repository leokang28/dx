use super::*;
use crate::domain::news_enrichment::SimilarNewsHit;
use chrono::{Duration, Utc};
use serde_json::json;

#[test]
fn real_20261210_headlines_classify_into_expected_authority_tiers() {
    // T1: Central Economic Work Conference
    let ce = classify_news_signal(
        "中央经济工作会议：提高劳动报酬和居民收入“两个比重”",
        "",
        "B",
        "cls",
    );
    assert_eq!(ce.authority_tier, AuthorityTier::T1);
    assert_eq!(ce.horizon, CatalystHorizon::Structural);
    assert_eq!(ce.novelty, CatalystNovelty::FirstOrUpgrade);
    assert_eq!(ce.notice_flag, NoticeFlag::None);
    assert!((ce.base_weight - 6.25).abs() < 1e-6);

    // Digest: CCTV Xinwen Lianbo 15-item omnibus MUST NOT spoof T2
    let digest = classify_news_signal("12月10日周四《新闻联播》要闻15条", "", "B", "cls");
    assert_eq!(digest.authority_tier, AuthorityTier::Digest);
    assert!((digest.base_weight - 0.2).abs() < 1e-6);

    // Digest: US pre-market roundup
    let us_digest = classify_news_signal(
        "美股盘前要闻一览：SpaceX 500亿美元数据中心项目获许可；博通称定制芯片正快速抢占GPU的市场份额",
        "",
        "B",
        "cls",
    );
    assert_eq!(us_digest.authority_tier, AuthorityTier::Digest);
    assert!((us_digest.base_weight - 0.2).abs() < 1e-6);

    // Soft wrapper citing Politburo MUST stay capped at T4 (no T1 spoofing)
    let soft_pol = classify_news_signal(
        "【风口研报·洞察】政治局会议定调努力稳住房地产市场",
        "",
        "C",
        "cls",
    );
    assert_eq!(soft_pol.authority_tier, AuthorityTier::T4);
    assert!((soft_pol.base_weight - 0.5).abs() < 1e-6);

    // T2: National standard kickoff for solid-state batteries
    let gb = classify_news_signal(
        "固态锂电池安全技术规范国标启动会召开 宁德时代、比亚迪等参会 测试标准成焦点",
        "",
        "B",
        "cls",
    );
    assert_eq!(gb.authority_tier, AuthorityTier::T2);
    assert_eq!(gb.horizon, CatalystHorizon::Mixed);
    assert_eq!(gb.novelty, CatalystNovelty::FirstOrUpgrade);
    assert!((gb.base_weight - 3.75).abs() < 1e-6);

    // T2: Ministry policy
    let miit = classify_news_signal(
        "工信部：要加快建设全球领先的信息基础设施体系 推进卫星互联网与地面网络等深度融合",
        "",
        "B",
        "cls",
    );
    assert_eq!(miit.authority_tier, AuthorityTier::T2);
    assert_eq!(miit.horizon, CatalystHorizon::Structural);

    // T3: Concrete corporate contract / M&A / DeepSeek IPO
    let order = classify_news_signal(
        "特锐德：签订5.5亿至5.8亿元算力中心电力模块采购合同",
        "",
        "B",
        "cls",
    );
    assert_eq!(order.authority_tier, AuthorityTier::T3);
    assert!((order.base_weight - 1.8).abs() < 1e-6);

    let ipo = classify_news_signal(
        "DeepSeek计划在明年2月初前提交IPO文件 估值约2500亿美元",
        "",
        "B",
        "cls",
    );
    assert_eq!(ipo.authority_tier, AuthorityTier::T3);
    assert_eq!(ipo.novelty, CatalystNovelty::FirstOrUpgrade);
    assert!((ipo.base_weight - 2.25).abs() < 1e-6);

    let ma = classify_news_signal(
        "珂玛科技：筹划购买沈阳晶润半导体控制权 股票停牌",
        "",
        "B",
        "cls",
    );
    assert_eq!(ma.authority_tier, AuthorityTier::T3);

    // Clarifications keep T4 positive baseline (0.5) + observational Clarification flag
    let clar1 = classify_news_signal(
        "3连板银宝山新：飞机制造业务非公司主营业务 相关订单金额极小",
        "",
        "B",
        "cls",
    );
    assert_eq!(clar1.authority_tier, AuthorityTier::T4);
    assert_eq!(clar1.notice_flag, NoticeFlag::Clarification);
    assert!((clar1.base_weight - 0.5).abs() < 1e-6);

    let clar2 = classify_news_signal(
        "2连板设计总院：量子科技与主营业务无直接关联",
        "",
        "C",
        "cls",
    );
    assert_eq!(clar2.authority_tier, AuthorityTier::T4);
    assert_eq!(clar2.notice_flag, NoticeFlag::Clarification);
    assert!((clar2.base_weight - 0.5).abs() < 1e-6);
}

#[test]
fn authentic_level_a_gets_boost_but_digest_does_not() {
    let a_t1 = classify_news_signal(
        "国务院常务会议：部署进一步促进消费扩容提质政策举措",
        "",
        "A",
        "cls",
    );
    assert_eq!(a_t1.authority_tier, AuthorityTier::T1);
    assert!((a_t1.base_weight - 6.0).abs() < 1e-6);

    let a_digest = classify_news_signal("盘前必读：今日要闻10条", "", "A", "cls");
    assert_eq!(a_digest.authority_tier, AuthorityTier::Digest);
    assert!((a_digest.base_weight - 0.2).abs() < 1e-6);
}

#[test]
fn diminishing_sum_and_policy_backing_decay_behave_monotonically() {
    // Single T1 headline (5.0) strictly outweighs three T4/digest wires (0.5 + 0.5 + 0.2).
    let t1_sum = diminishing_weighted_sum(&[5.0]);
    let noise_sum = diminishing_weighted_sum(&[0.5, 0.5, 0.2]);
    assert!(t1_sum > noise_sum * 4.0);

    // Two identical wires yield less than 2x (1 + 1/2^0.6 ≈ 1.6598).
    let pair = diminishing_weighted_sum(&[3.0, 3.0]);
    assert!(pair > 4.9 && pair < 5.05);

    // Half-life = 5 trading days: D+5 decays to exact half, D+11 expires to 0.
    let d5 = policy_backing_decayed_weight(5.0, 5);
    assert!((d5 - 2.5).abs() < 1e-5);
    assert_eq!(policy_backing_decayed_weight(5.0, 0), 0.0);
    assert_eq!(policy_backing_decayed_weight(5.0, 11), 0.0);
}

#[test]
fn l2_gating_historical_novelty_and_merge_guardrails_work() {
    use chrono::TimeZone;
    let eve = chrono_tz::Asia::Shanghai
        .with_ymd_and_hms(2026, 12, 10, 19, 0, 0)
        .single()
        .unwrap()
        .with_timezone(&Utc);

    let dig = classify_news_signal("12月10日周四《新闻联播》要闻15条", "", "B", "cls");
    assert!(!should_run_l2_signal_extraction(
        &dig,
        "B",
        eve,
        "12月10日周四《新闻联播》要闻15条",
        120
    ));

    let mut pol = classify_news_signal(
        "工信部：加快建设卫星互联网基础设施体系",
        "具体推进措施发布",
        "B",
        "cls",
    );
    assert!(should_run_l2_signal_extraction(
        &pol,
        "B",
        eve,
        "工信部：加快建设卫星互联网基础设施体系",
        80
    ));
    assert_eq!(pol.novelty, CatalystNovelty::ConcreteProgress);
    assert!((pol.base_weight - 3.0).abs() < 1e-6);

    // 30-day PIT high-similarity repeat downgrades to Reiteration (0.5x = 1.5), NOT zero
    let sim = vec![SimilarNewsHit {
        public_id: "hist_1".into(),
        published_at: Some(eve - Duration::days(7)),
        title: "工信部：加快建设卫星互联网基础设施体系".into(),
        snippet: String::new(),
        rerank_score: Some(3.1),
        fusion_score: None,
        vector_similarity: Some(0.92),
    }];
    apply_historical_novelty_check(&mut pol, &sim, eve, "B");
    assert_eq!(pol.novelty, CatalystNovelty::Reiteration);
    assert!((pol.base_weight - 1.5).abs() < 1e-6);

    // L2 merge preserves positive baseline & deterministic clarification notice guardrail
    let clar_l1 = classify_news_signal(
        "2连板设计总院：量子科技与主营业务无直接关联",
        "",
        "C",
        "cls",
    );
    let merged = merge_l2_signal_profile(
        &clar_l1,
        &json!({
            "authority_tier": "T2",
            "horizon": "pulse",
            "novelty": "concrete_progress",
            "notice_flag": "none",
            "reason": "公司澄清公告"
        }),
        "C",
        "deepseek-flash",
    )
    .unwrap();
    assert_eq!(merged.notice_flag, NoticeFlag::Clarification);
    assert_eq!(merged.authority_tier, AuthorityTier::T4);
    assert!((merged.base_weight - 0.5).abs() < 1e-6);
    assert_eq!(merged.provenance, SignalProvenance::LlmL2);
    assert_eq!(merged.model_version.as_deref(), Some("deepseek-flash"));

    // Foreign central banks must NOT be elevated to China T2 ministry policy.
    let ecb = classify_news_signal("欧洲央行：维持三大关键利率不变", "", "B", "cls");
    assert_ne!(ecb.authority_tier, AuthorityTier::T2);
    let boj = classify_news_signal("日本央行宣布上调政策利率25个基点", "", "B", "cls");
    assert_ne!(boj.authority_tier, AuthorityTier::T2);

    // Negated reduction announcements must NOT trigger RegulatoryRisk.
    let cancel_red = classify_news_signal("某公司：控股股东决定提前终止减持计划", "", "B", "cls");
    assert_ne!(cancel_red.notice_flag, NoticeFlag::RegulatoryRisk);

    // Body-only mention of "暂未形成营收" must NOT downgrade the whole industry news to Clarification.
    let body_note = classify_news_signal(
        "工信部：加快推进新型储能产业高质量发展",
        "部分早期技术路线暂未形成营收，但规模化方向明确。",
        "B",
        "cls",
    );
    assert_eq!(body_note.authority_tier, AuthorityTier::T2);
    assert_eq!(body_note.notice_flag, NoticeFlag::None);
}

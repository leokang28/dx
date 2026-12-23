use super::{extract::extract_domain_terms, lexicon::overlaps_hot_boards, *};
use std::collections::HashSet;

fn mk_stock(
    id: &str,
    name: &str,
    streak: usize,
    one_word: bool,
    seal: Option<&str>,
) -> EmergingClueStock {
    EmergingClueStock {
        security_id: id.into(),
        security_name: name.into(),
        daily_ret: Some(0.10),
        streak_days: streak,
        is_limit_up: true,
        is_one_word: one_word,
        first_seal_time: seal.map(str::to_string),
        amount_yi: 8.5,
        turnover_pct: Some(12.0),
    }
}

#[test]
fn detects_news_and_niche_dark_lines_and_excludes_top_hot_boards() {
    let top_hot: HashSet<String> = ["食品饮料".to_string(), "华为昇腾".to_string()].into();
    let cands = vec![
        DarkLineCandidate {
            stock: mk_stock("001001.SZ", "火箭甲", 2, true, Some("09:30")),
            niche_concepts: vec!["商业火箭".into(), "食品饮料".into()],
            news_titles: vec!["可回收火箭试飞取得突破 商业火箭产业链迎催化".into()],
            assoc_descs: vec!["公司主营商业火箭发动机零部件".into()],
        },
        DarkLineCandidate {
            stock: mk_stock("001002.SZ", "火箭乙", 1, false, Some("09:42")),
            niche_concepts: vec!["商业火箭".into()],
            news_titles: vec!["多地出台政策支持商业火箭发射基地建设".into()],
            assoc_descs: vec!["公司参与商业火箭结构件配套".into()],
        },
        DarkLineCandidate {
            stock: mk_stock("300888.SZ", "材料甲", 1, false, Some("10:15")),
            niche_concepts: vec!["PEEK材料".into()],
            news_titles: vec![],
            assoc_descs: vec!["子公司具备PEEK材料量产能力".into()],
        },
        DarkLineCandidate {
            stock: mk_stock("300889.SZ", "材料乙", 1, false, Some("10:30")),
            niche_concepts: vec!["PEEK材料".into()],
            news_titles: vec![],
            assoc_descs: vec!["公司研发PEEK轻量化材料用于机器人".into()],
        },
    ];

    let clues = detect_emerging_dark_lines(&cands, &top_hot, 6);
    assert_eq!(clues.len(), 2);
    // News-backed 商业火箭 ranks cleanly and excludes one-word 火箭甲 from actionable_candidates!
    let rocket = clues.iter().find(|c| c.clue_phrase == "商业火箭").unwrap();
    assert_eq!(rocket.clue_source, "news_co_mention");
    assert_eq!(rocket.stock_count, 2);
    assert_eq!(rocket.one_word_count, 1);
    assert_eq!(rocket.earliest_seal_time.as_deref(), Some("09:30"));
    assert_eq!(rocket.actionable_candidates, vec!["火箭乙(09:42封)"]);
    // Already-hot 食品饮料 MUST NOT appear in dark lines!
    assert!(!clues.iter().any(|c| c.clue_phrase == "食品饮料"));
    // Niche concept PEEK材料 surfaced cleanly!
    assert!(clues.iter().any(|c| c.clue_phrase == "PEEK材料"));
}

#[test]
fn extracts_unlisted_mixed_ascii_and_cjk_themes_without_hardcoding() {
    // Brand-new theme headlines NOT in DOMAIN_TERM_ANCHORS must be extracted cleanly.
    let ds_terms = extract_domain_terms("DeepSeek概念震荡拉升 浙大网新等多股涨停");
    assert!(
        ds_terms.iter().any(|t| t == "DeepSeek"),
        "expected DeepSeek from headline, got {ds_terms:?}"
    );
    let hw_terms = extract_domain_terms("早盘华为算力概念震荡走强 恒为科技等多股涨停");
    assert!(
        hw_terms.iter().any(|t| t == "华为算力"),
        "expected 华为算力 from headline, got {hw_terms:?}"
    );
    let clarify_terms = extract_domain_terms(
        "针对市场关注公司为“DeepSeek概念股”的情况，公司与深度求索无任何业务往来",
    );
    assert!(
        clarify_terms.iter().any(|t| t == "DeepSeek"),
        "expected DeepSeek from clarification quote, got {clarify_terms:?}"
    );
    // Generic noisy umbrella phrases must NOT become dark-line clues.
    let noisy_terms = extract_domain_terms("大消费板块反复活跃 公司澄清不属于热门概念股");
    assert!(
        !noisy_terms.iter().any(|t| t == "大消费" || t == "热门"),
        "unexpected noisy terms: {noisy_terms:?}"
    );

    // End-to-end clustering: merges headline + clarification + case variant into one clue
    // when DeepSeek概念 is not in Top-12 hot boards.
    let top_hot: HashSet<String> = ["电力".to_string(), "汽车".to_string()].into();
    let cands = vec![
        DarkLineCandidate {
            stock: mk_stock("002432.SZ", "九安医疗", 2, true, Some("09:30")),
            niche_concepts: vec!["DeepSeek概念".into()],
            news_titles: vec!["DeepSeek概念震荡拉升 浙大网新等多股涨停".into()],
            assoc_descs: vec![],
        },
        DarkLineCandidate {
            stock: mk_stock("000818.SZ", "航锦科技", 2, true, Some("09:30")),
            niche_concepts: vec![],
            news_titles: vec!["针对市场关注公司为“deepseek概念股”的情况".into()],
            assoc_descs: vec![],
        },
        DarkLineCandidate {
            stock: mk_stock("000409.SZ", "云鼎科技", 2, false, Some("09:30")),
            niche_concepts: vec!["DeepSeek概念".into()],
            news_titles: vec![],
            assoc_descs: vec![],
        },
    ];
    let clues = detect_emerging_dark_lines(&cands, &top_hot, 6);
    let ds = clues
        .iter()
        .find(|c| c.clue_phrase == "DeepSeek")
        .expect("expected merged DeepSeek dark-line clue");
    assert_eq!(ds.clue_source, "news_co_mention");
    assert_eq!(ds.stock_count, 3);
    assert_eq!(ds.one_word_count, 2);
    assert_eq!(ds.actionable_candidates, vec!["云鼎科技(2板·09:30)"]);

    // Once DeepSeek概念 enters Top-12 hot boards, dark-line detector cleanly suppresses it.
    let top_hot_with_ds: HashSet<String> = ["电力".to_string(), "DeepSeek概念".to_string()].into();
    let clues_after = detect_emerging_dark_lines(&cands, &top_hot_with_ds, 6);
    assert!(!clues_after.iter().any(|c| c.clue_phrase == "DeepSeek"));

    // Generic hot board `机器人` must NOT swallow niche dark line `人形机器人`;
    // conversely, specific hot board `固态电池` suppresses generic `电池`.
    let generic_hot: HashSet<String> = ["机器人".to_string(), "固态电池".to_string()].into();
    assert!(!overlaps_hot_boards("人形机器人", &generic_hot));
    assert!(overlaps_hot_boards("电池", &generic_hot));
}

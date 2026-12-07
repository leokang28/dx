//! Presentation names shared by research and comparison reports.
use crate::domain::research_capabilities::ResearchFeatureFamily;

pub(super) fn source_reason(value: &str) -> (&str, Option<&'static str>) {
    let prefixes = [
        "groups:",
        "news:",
        "historical_industry:",
        "historical_style:",
        "historical_concept:",
        "states:",
        "validated_members:",
    ];
    let mut value = value;
    while let Some(stripped) = prefixes
        .iter()
        .find_map(|prefix| value.strip_prefix(prefix))
    {
        value = stripped;
    }
    if value.starts_with("unverified_known_at:") {
        return (value, Some("准确公开时刻尚未核验"));
    }
    let translated = match value {
        "CNY_traded_amount_and_frozen_median; not_verified_free_float_turnover" => {
            "使用元计价成交额及冻结中位数，未核验自由流通换手率"
        }
        "adjusted_price_change_is_not_executable_total_return"
        | "raw_prices_and_factors_are_preserved; analysis_coordinate_not_total_return" => {
            "分析坐标价变化不等同可执行总回报，原价与因子保留"
        }
        "current_names_are_hints" => "当前证券名称仅作提示",
        "daily_publication_time_unverified" => "日线准确公开时刻尚未核验",
        "discovery_groups_not_independently_validated_members"
        | "group_members_not_independently_validated" => "群体成员尚未独立验证",
        "exploratory_not_research_eligible" | "exploratory_only" => {
            "仅限探索性分析，尚无研究有效资格"
        }
        "frozen_group_statistics; individual_edge_bodies_and_null_calculation_not_recomputed" => {
            "沿用原群体统计，未重算单条图边及零假设"
        }
        "historical_name_hints_and_unclassified_or_unmapped_candidates_remain_explicit" => {
            "名称线索、未分类及未映射候选均保留"
        }
        "independently_qualified_fixed_state_metrics_unavailable; original_denominator_retained" => {
            "缺少独立合格的固定池状态指标，原分母保留"
        }
        "links_are_not_causal_attribution" => "关联证据不表示因果归因",
        "market_only_does_not_control_industry_or_style" => "市场代理未控制行业与风格",
        "market_proxy_not_index_total_return" => "市场代理不等同指数总回报",
        "no_business_source_dataset" => "未选中业务事实数据集",
        "no_registered_historical_concept_membership_source" => "没有已登记的历史概念成分来源",
        "no_selected_member_validation_runs" => "未选中成员验证运行",
        "observed_daily_cross_section_only; per_sample_proxy_coverage_requires_checks" => {
            "仅覆盖已观测日线横截面，逐样本仍需检查代理覆盖"
        }
        "observed_daily_is_not_historical_listing_status" => "日线交易证据不等同历史上市状态",
        "only_selected_history_day_price_points; warmup_and_per_security_gaps_require_sample_checks" => {
            "仅含选定历史日价格点，仍需检查回看窗口和个股缺口"
        }
        "source_coverage_does_not_prove_no_news_outside_declared_windows" => {
            "未证明声明窗口以外没有新闻"
        }
        "stable_final_news; retained_structured_facts_and_excerpts_not_full_article_archive" => {
            "新闻为终稿，封存结构化事实和摘录，未归档全文"
        }
        "training_partition_only_sample_sufficiency_not_evaluated" => {
            "只能使用训练段统计，尚未判定样本充分性"
        }
        "unsupported_no_historical_membership" => "缺少历史行业成分",
        "unsupported_unverified_historical_units" => "历史风格指标及单位尚未核验",
        "unvalidated_candidate_groups_retained" => "未通过验证的候选群体仍完整保留",
        "warmup_and_per_security_gaps_require_sample_checks" => "仍需逐样本检查回看窗口与个股缺口",
        "analysis_coordinate_price_incomplete" => "分析坐标价格不完整",
        "mature_visible_numeric_label_required" => "缺少已成熟、当时可见的数值标签",
        "missing_trusted_first_seen" => "缺少可信的首次可用时间",
        "window_calendar_missing" => "窗口所需交易日历不足",
        _ => return (value, None),
    };
    (value, Some(translated))
}

pub(super) fn family(family: ResearchFeatureFamily) -> &'static str {
    match family {
        ResearchFeatureFamily::PriceHistory => "历史价格",
        ResearchFeatureFamily::TurnoverHistory => "历史量额",
        ResearchFeatureFamily::MarketProxy => "市场代理",
        ResearchFeatureFamily::HistoricalIndustry => "历史行业",
        ResearchFeatureFamily::HistoricalStyle => "历史风格",
        ResearchFeatureFamily::HistoricalConcept => "历史概念",
        ResearchFeatureFamily::News => "新闻",
        ResearchFeatureFamily::AbnormalGroups => "异常群体",
        ResearchFeatureFamily::DynamicLinks => "动态关联",
        ResearchFeatureFamily::ValidatedMembers => "独立验证成员",
        ResearchFeatureFamily::States => "状态",
    }
}

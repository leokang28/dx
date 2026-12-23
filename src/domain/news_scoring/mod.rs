//! Pure deterministic L1 news authority & signal scoring engine for A-share post-close review.
mod classifier;
mod rules;
#[cfg(test)]
mod tests;
mod types;

pub use classifier::{
    apply_historical_novelty_check, classify_news_signal, diminishing_weighted_sum,
    effective_board_news_weight, merge_l2_signal_profile, policy_backing_decayed_weight,
    should_run_l2_signal_extraction,
};
pub use rules::{is_digest_or_recap_title, normalize_news_level};
pub use types::{
    AuthorityTier, CatalystHorizon, CatalystNovelty, NewsSignalProfile, NoticeFlag,
    SignalProvenance, l2_extract_output_schema,
};

pub const NEWS_SCORING_RULE_VERSION: &str = "dx-news-signal-l1-v1";
pub const L2_EXTRACT_TASK_ID: &str = "dx-news-signal-l2-v1";
pub const POLICY_BACKING_LOOKBACK_DAYS: usize = 10;
pub const POLICY_BACKING_HALF_LIFE_DAYS: f64 = 5.0;

pub const L2_EXTRACT_RUBRIC: &str = r#"你是A股盘后投研新闻权威度与催化属性标注器。只输出严格符合 output_schema 的 JSON，不要做多空涨跌预测。
1. authority_tier（权威层级，仅做正向权威分级）：
   - T1：中共中央政治局会议、中央经济工作会议、中央财经/金融委、国务院常务会议（国常会）、中共中央/国务院发文、全国人大、政府工作报告、国家五年规划纲要（如十五五）等顶层直发消息。注意：研报或媒体二手解读顶层会议绝不能标T1，只能标T4。
   - T2：核心部委（发改委/工信部/财政部/央行/证监会/国资委/商务部/能源局等）正式政策、国家标准/GB技术规范、省级多年产业行动方案、《人民日报》头版/仲音/评论员、《求是》、新华社权威发布、《新闻联播》单条专题。
   - T3：一手硬事实与实质突破——上市公司重大合同/收购控股权/停牌重组/业绩大幅预增、产品涨价或权威产销数据、外资举牌增持、头部科技/产业巨头实质进展（如IPO推进、重大项目获许可、量产下线、并网投运）。
   - T4：普通快讯、券商研报/风口研报/电报解读/机构调研、互动易问答、盘中涨跌异动播报、框架意向协议、以及个股澄清/无直接关联/减持/问询/外部限制提示公告（澄清公告固定归T4并在notice_flag标注clarification，不归零）。
   - Digest：多条拼盘综述（如《新闻联播》要闻N条、美股盘前要闻一览、隔夜全球要闻、早报晚报、收评午评、涨停分析、投资日历）。
2. horizon（时间久期）：
   - structural：国家长期规划、五年规划、顶层制度改革、多年产业行动方案；
   - mixed：兼具即时催化与中长期规范意义（如国标启动会、个人养老金制度扩容）；
   - pulse：短期事件脉冲或常规公司动态。
3. novelty（增量新颖度，结合 context 中近30天相似历史新闻判断）：
   - first_or_upgrade：首提新方向、措辞明显升级、首次量化细则/国标启动/重大首次突破；
   - concrete_progress：正常新增落地进展；
   - reiteration：与近30天 context 高度相似的常规重申、旧闻复读或无新增量化进展。
4. notice_flag（客观事实标签，不扣分）：
   - none：正常催化/事实；
   - clarification：澄清/非主营/无直接关联/订单极小/暂未形成收入/尚处初期；
   - regulatory_risk：减持/问询函/立案/警示函/停牌核查/严重异常波动；
   - external_headwind：海外禁令/双反调查/制裁/机构下调目标价/取消上市地位。
5. reason：不超过36字中文客观依据。"#;

pub(super) fn round6(v: f64) -> f64 {
    if !v.is_finite() {
        0.0
    } else {
        let r = (v * 1_000_000.0).round() / 1_000_000.0;
        if r == 0.0 { 0.0 } else { r }
    }
}

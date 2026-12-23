//! L1 subject-slot extraction, T1/T2 institutional rules, notice flags, and chatter filters.
use super::types::NoticeFlag;

/// Normalize raw news level while preserving authentic `"A"` distinct from `"B"` and `"C"`.
pub fn normalize_news_level(level: &str) -> &'static str {
    let trimmed = level.trim();
    if trimmed.eq_ignore_ascii_case("A") {
        "A"
    } else if trimmed.eq_ignore_ascii_case("B") {
        "B"
    } else {
        "C"
    }
}

/// Detect omnibus recaps, multi-item digests, daily calendars, and market-close roundups.
/// Shared by both `news_enrichment` semantic gating and L1 `AuthorityTier::Digest` classification.
pub fn is_digest_or_recap_title(title: &str) -> bool {
    const DIGEST_PATTERNS: &[&str] = &[
        "涨停分析",
        "涨停复盘",
        "连板股分析",
        "竞价看龙头",
        "收评",
        "午评",
        "龙虎榜",
        "新闻精选",
        "早报",
        "晚报",
        "盘前必读",
        "投资日历",
        "收盘播报",
        "早盘必读",
        "财联社早知道",
        "舆情热点",
        "要闻一览",
        "隔夜全球要闻",
        "你需要知道的",
        "ETF收盘",
        "ETF午评",
        "ETF开盘",
        "大宗交易",
        "融资融券",
    ];
    if DIGEST_PATTERNS.iter().any(|p| title.contains(p)) {
        return true;
    }
    // Catch omnibus broadcasts like `12月10日周四《新闻联播》要闻15条` or `新闻联播要闻汇总`.
    if title.contains("新闻联播") && (title.contains("要闻") || title.contains("汇总")) {
        return true;
    }
    // Catch numbered roundup titles like `今日要闻10条` / `盘前要闻8条`.
    if title.contains("要闻") && title.contains("条") {
        return true;
    }
    false
}

/// Extract the leading publisher/actor subject before a colon (`：` / `:`) or after a standard
/// Cailianpress dateline prefix (`财联社X月X日电，`).
pub(super) fn extract_subject_slot<'a>(title: &'a str, content: &'a str) -> Option<&'a str> {
    let t = title.trim();
    // Colon-prefixed headline subject: e.g. `中央经济工作会议：...`, `工信部：...`
    let colon_pos = t.find('：').into_iter().chain(t.find(':')).min();
    if let Some(pos) = colon_pos {
        let prefix = t[..pos].trim();
        let char_len = prefix.chars().count();
        if (2..=32).contains(&char_len) && !prefix.starts_with('【') {
            return Some(prefix);
        }
    }
    // Dateline subject in title or opening sentence of content: `财联社12月10日电，...`
    for src in [t, content.trim()] {
        for sep in ["日电，", "日电,"] {
            if let Some(idx) = src.find(sep) {
                let after = src[idx + sep.len()..].trim();
                let clause: &str = after
                    .split(['，', ',', '。', '；', ';', '：', ':'])
                    .next()
                    .unwrap_or("")
                    .trim();
                if clause.chars().count() >= 2 {
                    return Some(clause);
                }
            }
        }
    }
    // Fallback to the leading phrase of a clean non-wrapped headline (e.g. `山东印发...`, `固态锂电池...国标启动会召开`)
    if !t.is_empty() && !t.starts_with('【') {
        let lead = t.split(['，', ',', ' ']).next().unwrap_or(t).trim();
        if lead.chars().count() >= 2 {
            return Some(lead);
        }
    }
    None
}

pub(super) fn title_has_active_reduction(title: &str) -> bool {
    if !title.contains("减持") {
        return false;
    }
    const NEGATED_REDUCTION: &[&str] = &[
        "终止减持",
        "提前终止减持",
        "不减持",
        "承诺不减持",
        "放弃减持",
        "取消减持",
        "未减持",
        "暂停减持",
        "不实施减持",
    ];
    if NEGATED_REDUCTION.iter().any(|tok| title.contains(tok)) {
        return false;
    }
    true
}

pub(super) fn detect_notice_flag(title: &str, _content: &str) -> NoticeFlag {
    const REGULATORY_TOKENS: &[&str] = &[
        "问询函",
        "立案调查",
        "警示函",
        "停牌核查",
        "严重异常波动",
        "退市风险",
        "监管函",
        "行政处罚",
    ];
    if title_has_active_reduction(title) || REGULATORY_TOKENS.iter().any(|tok| title.contains(tok))
    {
        return NoticeFlag::RegulatoryRisk;
    }

    const CLARIFICATION_TOKENS: &[&str] = &[
        "澄清",
        "无直接关联",
        "无实质影响",
        "暂未形成收入",
        "暂未形成营收",
        "非公司主营",
        "非主营业务",
        "订单金额极小",
        "收入占比不到",
        "占比极小",
        "不涉及",
        "风险提示",
        "较难收敛",
        "没有“",
        "暂无在手订单",
        "无相关业务",
        "尚处于初期阶段",
    ];
    if CLARIFICATION_TOKENS.iter().any(|tok| title.contains(tok))
        || (title.contains("没有") && title.contains("在手订单"))
    {
        return NoticeFlag::Clarification;
    }

    const EXTERNAL_HEADWIND_TOKENS: &[&str] = &[
        "双反调查",
        "反倾销调查",
        "下调目标价",
        "目标价从",
        "取消上市地位",
        "取消豁免",
        "禁止所有中国",
        "制裁",
        "明确抵制",
        "实体清单",
    ];
    if EXTERNAL_HEADWIND_TOKENS
        .iter()
        .any(|tok| title.contains(tok))
        || (title.contains("取消") && title.contains("上市地位"))
    {
        return NoticeFlag::ExternalHeadwind;
    }

    NoticeFlag::None
}

pub(super) fn is_soft_wrapper_or_chatter(title: &str, content: &str, level: &str) -> bool {
    const SOFT_TOKENS: &[&str] = &[
        "【风口研报",
        "【电报解读",
        "【机构调研",
        "【公告全知道",
        "【大佬持仓",
        "研报",
        "风口研报",
        "点评",
        "互动易",
        "互动平台",
        "在互动",
        "异动拉升",
        "震荡拉升",
        "午后拉升",
        "震荡走高",
        "震荡反弹",
        "大幅拉升",
        "涨势扩大",
        "延续强势",
        "逆势走强",
        "概念股活跃",
        "板块异动",
        "板块爆发",
        "框架协议",
        "战略合作意向",
        "市场传闻",
        "网传",
        "据传",
        "小作文",
    ];
    if SOFT_TOKENS.iter().any(|tok| title.contains(tok)) {
        return true;
    }
    // Index / intraday price tick flashes like `创业板指涨逾3% 芯片股大幅拉升` or `香港恒生指数收跌0.49%`
    if (title.contains("指数") || title.contains("创业板指") || title.contains("科创50"))
        && (title.contains("涨逾")
            || title.contains("跌逾")
            || title.contains("涨超")
            || title.contains("跌超")
            || title.contains("收涨")
            || title.contains("收跌")
            || title.contains("高开")
            || title.contains("反弹"))
    {
        return true;
    }
    if level == "C" && (content.contains("在互动平台表示") || content.contains("分析师看好"))
    {
        return true;
    }
    false
}

pub(super) fn match_t1_subject(subject: &str, title: &str) -> Option<&'static str> {
    const T1_SUBJECTS: &[&str] = &[
        "中共中央政治局",
        "政治局会议",
        "政治局常委会",
        "中央经济工作会议",
        "中央金融工作会议",
        "中央财经委员会",
        "中央财经委",
        "中央金融委",
        "中央深改委",
        "中央全面深化改革委员会",
        "国务院常务会议",
        "国常会",
        "中共中央、国务院",
        "中共中央办公厅",
        "国务院办公厅",
        "国务院印发",
        "国务院批复",
        "全国人大常委会",
        "全国人大",
        "政府工作报告",
        "十五五规划",
        "“十五五”规划",
        "十四五规划",
        "中央一号文件",
        "三中全会",
        "四中全会",
        "五中全会",
    ];
    for pat in T1_SUBJECTS {
        if subject.contains(pat) {
            return Some(pat);
        }
    }
    // Exact `国务院` as subject (avoid matching foreign state department `美国国务院`)
    if subject.contains("国务院")
        && !subject.contains("美国国务院")
        && !subject.contains("美国务院")
    {
        return Some("国务院");
    }
    // National Five-Year Plan纲要/建议 appearing directly in a clean primary title
    if (title.contains("“十五五”规划纲要") || title.contains("十五五规划建议"))
        && !title.starts_with('【')
    {
        return Some("十五五规划");
    }
    None
}

pub(super) fn match_t2_subject(subject: &str, title: &str) -> Option<&'static str> {
    const T2_SUBJECTS: &[&str] = &[
        "国家发改委",
        "发改委",
        "工信部",
        "工业和信息化部",
        "财政部",
        "央行",
        "中国人民银行",
        "证监会",
        "中国证监会",
        "国资委",
        "国务院国资委",
        "商务部",
        "科技部",
        "国家能源局",
        "能源局",
        "国家数据局",
        "金融监管总局",
        "国家金融监督管理总局",
        "住建部",
        "农业农村部",
        "卫健委",
        "国家医保局",
        "医保局",
        "国家药监局",
        "交通运输部",
        "自然资源部",
        "生态环境部",
        "市场监管总局",
        "国家网信办",
        "网信办",
        "国家外汇局",
        "国家统计局",
        "民航局",
        "国防科工局",
        "人民日报",
        "求是",
        "新华社",
        "新闻联播",
        "央视新闻",
        "经济日报",
    ];
    for pat in T2_SUBJECTS {
        if subject.contains(pat) {
            // Avoid matching overseas/foreign central banks or generic press quotes
            const FOREIGN_CENTRAL_BANKS: &[&str] = &[
                "欧央行",
                "欧洲央行",
                "日央行",
                "日本央行",
                "英央行",
                "英国央行",
                "韩央行",
                "韩国央行",
                "瑞央行",
                "瑞士央行",
                "澳洲联储",
                "澳大利亚央行",
                "加拿大央行",
                "印尼央行",
                "土耳其央行",
                "巴西央行",
                "俄罗斯央行",
                "印度央行",
                "墨西哥央行",
                "新西兰央行",
                "南非央行",
                "泰国央行",
                "菲律宾央行",
                "新加坡金管局",
            ];
            if *pat == "央行" && FOREIGN_CENTRAL_BANKS.iter().any(|fb| subject.contains(fb)) {
                continue;
            }
            return Some(pat);
        }
    }
    // National standards / official technical specifications / national system directives / provincial multi-year plans
    if title.contains("国标")
        || title.contains("国家标准")
        || title.contains("GB ")
        || title.contains("GB/")
        || (title.contains("技术规范")
            && (title.contains("启动") || title.contains("发布") || title.contains("征求意见")))
        || (title.contains("公开征求意见") && title.contains('《'))
    {
        return Some("国家标准/规范");
    }
    if title.contains("我国将建立") || title.contains("我国将出台") || title.contains("我国将印发")
    {
        return Some("国家体系建设");
    }
    if (title.contains("印发") || title.contains("出台"))
        && (title.contains("三年行动计划")
            || title.contains("行动方案")
            || title.contains("实施方案")
            || title.contains("若干措施")
            || title.contains("发展规划"))
    {
        return Some("政策行动方案");
    }
    None
}

pub(super) fn is_weak_ceremonial_action(title: &str) -> bool {
    const STRONG_ACTIONS: &[&str] = &[
        "印发",
        "出台",
        "通过",
        "部署",
        "定调",
        "启动",
        "明确",
        "强调",
        "提出",
        "要求",
        "推进",
        "优化",
        "提高",
        "促进",
        "加快",
        "降准",
        "降息",
        "专项债",
        "补贴",
        "国标",
        "立法",
        "批复",
        "征求意见",
        "发布",
        "实施",
        "扩容",
    ];
    if STRONG_ACTIONS.iter().any(|tok| title.contains(tok)) {
        return false;
    }
    const WEAK_ACTIONS: &[&str] = &[
        "出席论坛",
        "致辞",
        "调研",
        "接受采访",
        "呼吁",
        "表示期待",
        "会见",
        "座谈",
    ];
    WEAK_ACTIONS.iter().any(|tok| title.contains(tok))
}

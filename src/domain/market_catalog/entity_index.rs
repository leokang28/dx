//! Deterministic stock entity matcher with generic-noun and broker-citation guards.
use super::types::SecurityMeta;
use chrono::NaiveDate;
use std::collections::{BTreeMap, HashMap};

type PrefixPatterns = HashMap<(char, char), Vec<(Vec<char>, usize)>>;

const GENERIC_COLLISION_STOCK_NAMES: &[&str] = &[
    "机器人",
    "农产品",
    "太平洋",
    "太阳能",
    "新产业",
    "中国软件",
    "中国电影",
    "中国出版",
    "国际医学",
    "数字政通",
    "航天信息",
    "第一创业",
    "商业城",
    "医药商业",
    "新材料",
    "新能源",
    "人工智能",
    "大数据",
    "云计算",
    "物联网",
    "半导体",
];

const RESEARCH_CITE_TOKENS: &[&str] = &[
    "研报",
    "报告",
    "指出",
    "认为",
    "表示",
    "点评",
    "预测",
    "维持",
    "评级",
    "测算",
    "预计",
    "分析师",
    "团队",
    "观点",
    "首席",
    "发布研究",
    "研判",
    "称",
];

const CORPORATE_SUBJECT_FOLLOWERS: &[&str] = &[
    "：", ":", "(", "（", "公告", "涨停", "跌停", "股份", "公司", "拟", "披露", "发布", "签署",
    "签订", "中标", "回应", "互动", "一字", "盘中", "午后", "拉升", "大涨", "大跌",
];

fn is_generic_collision_name(name: &str) -> bool {
    GENERIC_COLLISION_STOCK_NAMES.contains(&name)
}

fn is_financial_institution_name(name: &str) -> bool {
    name.ends_with("证券")
        || matches!(
            name,
            "中金公司"
                | "东方财富"
                | "同花顺"
                | "大智慧"
                | "指南针"
                | "招商银行"
                | "中国银行"
                | "工商银行"
                | "建设银行"
                | "农业银行"
                | "交通银行"
                | "兴业银行"
                | "平安银行"
                | "民生银行"
                | "中信银行"
                | "光大银行"
                | "浦发银行"
                | "中国人寿"
                | "中国平安"
        )
}

fn context_window_after(chars: &[char], end: usize, max_len: usize) -> String {
    chars[end..chars.len().min(end + max_len)].iter().collect()
}

fn context_window_before(chars: &[char], start: usize, max_len: usize) -> String {
    chars[start.saturating_sub(max_len)..start].iter().collect()
}

/// Fast deterministic multi-pattern Chinese equity matcher (zero extra crates).
/// Guards against generic Chinese noun collisions (e.g. "机器人", "农产品", "太阳能", "太平洋")
/// and excludes broker/bank analyst research-report citations (e.g. "中信证券研报指出...").
pub struct EntityIndex {
    metas: Vec<SecurityMeta>,
    by_code6: HashMap<String, usize>,
    by_prefix2: PrefixPatterns,
}

impl EntityIndex {
    pub fn build(metas: Vec<SecurityMeta>) -> Self {
        let mut by_code6 = HashMap::with_capacity(metas.len());
        let mut by_prefix2: PrefixPatterns = HashMap::new();
        for (idx, m) in metas.iter().enumerate() {
            if let Some(code6) = m.code.split('.').next()
                && code6.len() == 6
                && code6.bytes().all(|b| b.is_ascii_digit())
            {
                by_code6.insert(code6.to_string(), idx);
            }
            let clean = m.name.trim().replace([' ', '\u{3000}'], "");
            let chars: Vec<char> = clean.chars().collect();
            if chars.len() >= 3 {
                by_prefix2
                    .entry((chars[0], chars[1]))
                    .or_default()
                    .push((chars.clone(), idx));
            }
            let stripped = clean
                .strip_prefix("*ST")
                .or_else(|| clean.strip_prefix("ST"))
                .unwrap_or("");
            let schars: Vec<char> = stripped.chars().collect();
            if schars.len() >= 3 && schars != chars {
                by_prefix2
                    .entry((schars[0], schars[1]))
                    .or_default()
                    .push((schars, idx));
            }
        }
        for list in by_prefix2.values_mut() {
            list.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.1.cmp(&b.1)));
            list.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
        }
        Self {
            metas,
            by_code6,
            by_prefix2,
        }
    }

    /// Returns `(security_index, matched_by)` sorted & deduped.
    pub fn match_text(
        &self,
        text: &str,
        effective_session: NaiveDate,
    ) -> Vec<(usize, &'static str)> {
        let mut found: BTreeMap<usize, &'static str> = BTreeMap::new();
        let chars: Vec<char> = text.chars().take(1800).collect();
        let n = chars.len();
        let mut i = 0;
        while i < n {
            if chars[i].is_ascii_digit() {
                let start = i;
                while i < n && chars[i].is_ascii_digit() {
                    i += 1;
                }
                if i - start == 6 {
                    let prev_ok = start == 0 || !chars[start - 1].is_ascii_alphanumeric();
                    let next_ok = i == n || !chars[i].is_ascii_alphanumeric();
                    if prev_ok && next_ok {
                        let code6: String = chars[start..i].iter().collect();
                        if let Some(&idx) = self.by_code6.get(&code6)
                            && self.eligible_on(idx, effective_session)
                        {
                            found.insert(idx, "code");
                        }
                    }
                }
                continue;
            }
            if i + 2 < n
                && let Some(cands) = self.by_prefix2.get(&(chars[i], chars[i + 1]))
            {
                for (pat, idx) in cands {
                    let plen = pat.len();
                    if i + plen <= n && chars[i..i + plen] == pat[..] {
                        if self.eligible_on(*idx, effective_session)
                            && self.passes_context_guard(*idx, &chars, i, i + plen)
                        {
                            found.entry(*idx).or_insert("name_hint");
                        }
                        break;
                    }
                }
            }
            i += 1;
        }
        found.into_iter().collect()
    }

    fn passes_context_guard(&self, idx: usize, chars: &[char], start: usize, end: usize) -> bool {
        let name = self.metas[idx].name.trim();
        let after = context_window_after(chars, end, 16);
        let before = context_window_before(chars, start, 6);

        if is_generic_collision_name(name) {
            let preceded_by_compound = before.chars().last().is_some_and(|c| {
                !matches!(
                    c,
                    '【' | '[' | ' ' | '\n' | '，' | '、' | '。' | '；' | '：' | ':' | '"' | '“'
                )
            });
            if preceded_by_compound {
                return false;
            }
            let has_subject_cue = CORPORATE_SUBJECT_FOLLOWERS
                .iter()
                .any(|cue| after.starts_with(cue));
            if !has_subject_cue {
                return false;
            }
        }

        if is_financial_institution_name(name)
            && RESEARCH_CITE_TOKENS.iter().any(|tok| after.contains(tok))
        {
            return false;
        }

        true
    }

    fn eligible_on(&self, idx: usize, session: NaiveDate) -> bool {
        let m = &self.metas[idx];
        if let Some(list_d) = m.list_date
            && list_d > session
        {
            return false;
        }
        if let Some(delist_d) = m.delist_date
            && delist_d < session
        {
            return false;
        }
        true
    }

    pub fn meta(&self, idx: usize) -> &SecurityMeta {
        &self.metas[idx]
    }
}

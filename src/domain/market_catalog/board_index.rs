//! CLS concept aliases, keyword derivation, and fast `BoardKeywordIndex` matching.
use super::types::ConceptBoardDef;
use std::collections::{BTreeMap, HashMap};

fn extra_cls_aliases(board_name: &str) -> &'static [&'static str] {
    match board_name {
        "CPO" => &["光模块", "共封装光学", "800G", "1.6T"],
        "液冷IDC" => &["液冷", "液冷服务器", "浸没式液冷"],
        "低空经济" => &["eVTOL", "飞行汽车", "低空"],
        "AI模型" => &["大模型", "GPT", "Claude", "Gemini", "通义千问", "豆包"],
        "DeepSeek概念" => &["深度求索", "DeepSeek-R1", "DeepSeek-V3"],
        "AI智能体" => &["Agent", "智能体", "AI Agent"],
        "可控核聚变" => &["核聚变", "人造太阳", "托卡马克"],
        "商业航天" => &["商业火箭", "星链", "千帆星座", "卫星互联网"],
        "人形机器人" => &["具身智能", "宇树", "Optimus", "灵巧手", "行星滚柱丝杠"],
        "固态电池" => &["半固态电池", "全固态电池", "硫化物电解质"],
        "算力芯片" => &["AI芯片", "国产算力", "GPU", "ASIC"],
        "华为昇腾" => &["昇腾", "Ascend", "鲲鹏", "昇腾AI"],
        "华为鸿蒙" => &["鸿蒙", "HarmonyOS", "纯血鸿蒙", "开源鸿蒙"],
        "华为海思" => &["海思", "麒麟芯片"],
        "华为云" => &["盘古大模型"],
        "存储器" => &["存储芯片", "DRAM", "NAND", "闪存", "存储模组"],
        "AI眼镜" => &["智能眼镜", "AR眼镜"],
        "脑机接口" => &["脑机"],
        "量子科技" => &["量子计算", "量子通信"],
        "创新药" => &["GLP-1", "ADC药物", "双抗", "出海BD"],
        "有色·锑" => &["金属锑", "锑价", "锑矿"],
        "有色·铝" => &["电解铝", "氧化铝", "铝价"],
        "有色·锌" => &["精炼锌", "锌价", "锌矿"],
        "有色·钒" => &["钒电池", "五氧化二钒"],
        "盐" => &["盐业", "食盐", "原盐"],
        _ => &[],
    }
}

fn derive_cls_keywords(board_name: &str) -> Vec<String> {
    let trimmed = board_name.trim();
    if matches!(
        trimmed,
        "消费精选"
            | "山西国资"
            | "重庆国资"
            | "福建国资"
            | "深圳国资"
            | "广西国资"
            | "新疆国资"
            | "北京国资"
            | "山东国资"
            | "广东国资"
            | "上海国资"
            | "江苏国资"
            | "浙江国资"
            | "四川国资"
            | "湖南国资"
            | "湖北国资"
            | "河南国资"
            | "安徽国资"
            | "陕西国资"
            | "辽宁国资"
            | "吉林国资"
            | "黑龙江国资"
            | "天津国资"
            | "河北国资"
            | "江西国资"
            | "云南国资"
            | "贵州国资"
    ) {
        return Vec::new();
    }
    let mut kws = Vec::new();
    if trimmed.contains('·') {
        kws.push(trimmed.to_string());
    } else if trimmed.chars().count() >= 2 {
        kws.push(trimmed.to_string());
        for suffix in ["概念", "产业链", "产业", "行业"] {
            if let Some(base) = trimmed.strip_suffix(suffix)
                && base.chars().count() >= 2
                && !matches!(
                    base,
                    "保险" | "期货" | "其他" | "综合" | "科技" | "制造" | "服务"
                )
            {
                kws.push(base.to_string());
            }
        }
    }
    for &alias in extra_cls_aliases(trimmed) {
        kws.push(alias.to_string());
    }
    kws.sort();
    kws.dedup();
    kws
}

type ZhKeywordBuckets = HashMap<(char, char), Vec<(Vec<char>, String, usize)>>;

pub(crate) struct BoardKeywordIndex {
    pub(crate) boards: Vec<ConceptBoardDef>,
    ascii_kws: Vec<(String, usize)>,
    zh_prefix2: ZhKeywordBuckets,
}

impl BoardKeywordIndex {
    pub(crate) fn build(
        boards: Vec<ConceptBoardDef>,
        custom_kws: Option<&HashMap<String, Vec<String>>>,
    ) -> Self {
        let mut ascii_kws = Vec::new();
        let mut zh_prefix2: ZhKeywordBuckets = HashMap::new();
        for (idx, b) in boards.iter().enumerate() {
            let kws = if let Some(map) = custom_kws {
                map.get(&b.board_code).cloned().unwrap_or_default()
            } else {
                derive_cls_keywords(&b.board_name)
            };
            for kw in kws {
                if kw.is_empty() {
                    continue;
                }
                if kw.is_ascii() {
                    if kw.len() >= 2 {
                        ascii_kws.push((kw.to_ascii_uppercase(), idx));
                    }
                } else {
                    let chars: Vec<char> = kw.chars().collect();
                    if chars.len() >= 2 {
                        zh_prefix2
                            .entry((chars[0], chars[1]))
                            .or_default()
                            .push((chars, kw, idx));
                    }
                }
            }
        }
        for list in zh_prefix2.values_mut() {
            list.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.2.cmp(&b.2)));
        }
        Self {
            boards,
            ascii_kws,
            zh_prefix2,
        }
    }

    pub(crate) fn match_text(&self, text: &str) -> Vec<(usize, String)> {
        let mut found: BTreeMap<usize, String> = BTreeMap::new();
        let chars: Vec<char> = text.chars().take(600).collect();
        let n = chars.len();
        for i in 0..n {
            if i + 1 < n
                && let Some(cands) = self.zh_prefix2.get(&(chars[i], chars[i + 1]))
            {
                for (pat, kw, b_idx) in cands {
                    let plen = pat.len();
                    if i + plen <= n && chars[i..i + plen] == pat[..] {
                        found.entry(*b_idx).or_insert_with(|| kw.clone());
                    }
                }
            }
        }
        let upper = text
            .chars()
            .take(600)
            .collect::<String>()
            .to_ascii_uppercase();
        let ubytes = upper.as_bytes();
        for (kw, b_idx) in &self.ascii_kws {
            if found.contains_key(b_idx) {
                continue;
            }
            let kb = kw.as_bytes();
            let klen = kb.len();
            let mut pos = 0;
            while pos + klen <= ubytes.len() {
                if let Some(rel) = upper[pos..].find(kw.as_str()) {
                    let start = pos + rel;
                    let end = start + klen;
                    let prev_ok = start == 0 || !ubytes[start - 1].is_ascii_alphanumeric();
                    let next_ok = end == ubytes.len() || !ubytes[end].is_ascii_alphanumeric();
                    if prev_ok && next_ok {
                        found.insert(*b_idx, kw.clone());
                        break;
                    }
                    pos = start + 1;
                } else {
                    break;
                }
            }
        }
        found.into_iter().collect()
    }
}

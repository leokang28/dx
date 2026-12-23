//! Broker TSV/CSV ledger parser and security/operation normalization helpers.
use super::types::ParsedRow;
use crate::domain::error::{DomainError, Result};
use chrono::{NaiveDate, NaiveTime};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use std::str::FromStr;

pub(super) fn clean_cell(raw: &str) -> String {
    let mut s = raw.trim().trim_start_matches('\u{feff}').trim();
    if let Some(inner) = s.strip_prefix("=\"") {
        s = inner.trim_end_matches('"');
    } else {
        s = s.trim_matches('"');
    }
    s.trim().to_string()
}

pub(super) fn normalize_stock_code(raw: &str) -> String {
    let s = clean_cell(raw);
    if s.is_empty() {
        return String::new();
    }
    if s.chars().all(|c| c.is_ascii_digit()) && s.len() < 6 {
        format!("{s:0>6}")
    } else {
        s
    }
}

pub fn to_ts_code(code: &str) -> String {
    if code.contains('.') {
        return code.to_string();
    }
    if code.starts_with('6') || code.starts_with('9') {
        format!("{code}.SH")
    } else if code.starts_with('8') || code.starts_with('4') || code.starts_with("92") {
        format!("{code}.BJ")
    } else {
        format!("{code}.SZ")
    }
}

pub(super) fn limit_threshold_for_code(code: &str, name: &str) -> f64 {
    if code.starts_with('8') || code.starts_with('4') || code.starts_with("92") {
        0.30
    } else if code.starts_with("30") || code.starts_with("68") {
        0.20
    } else if name.contains("ST") {
        0.05
    } else {
        0.10
    }
}

/// Split a delimited CSV/TSV line while honoring RFC-4180 double-quoted fields containing delimiters.
pub(super) fn split_delim_line(line: &str, delim: char) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '"' {
            if in_quotes && chars.peek() == Some(&'"') {
                cur.push('"');
                chars.next();
            } else {
                in_quotes = !in_quotes;
            }
        } else if ch == delim && !in_quotes {
            fields.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
    }
    fields.push(cur);
    fields
}

pub(super) fn board_label_for_code(code: &str) -> &'static str {
    if code.starts_with("30") {
        "创业板(20cm)"
    } else if code.starts_with("68") {
        "科创板(20cm)"
    } else if code.starts_with("00") {
        "深主板(10cm)"
    } else if code.starts_with("60") {
        "沪主板(10cm)"
    } else if code.starts_with('8') || code.starts_with('4') || code.starts_with("92") {
        "北交所(30cm)"
    } else {
        "其他"
    }
}

pub(super) fn parse_date(raw: &str) -> Option<NaiveDate> {
    let s = clean_cell(raw);
    NaiveDate::parse_from_str(&s, "%Y%m%d")
        .or_else(|_| NaiveDate::parse_from_str(&s, "%Y-%m-%d"))
        .or_else(|_| NaiveDate::parse_from_str(&s, "%Y/%m/%d"))
        .ok()
}

pub(super) fn parse_time(raw: &str) -> (NaiveTime, String) {
    let s = clean_cell(raw);
    if let Ok(t) = NaiveTime::parse_from_str(&s, "%H:%M:%S") {
        return (t, t.format("%H:%M:%S").to_string());
    }
    if let Ok(t) = NaiveTime::parse_from_str(&s, "%H:%M") {
        return (t, t.format("%H:%M:%S").to_string());
    }
    if let Ok(t) = NaiveTime::parse_from_str(&s, "%H%M%S") {
        return (t, t.format("%H:%M:%S").to_string());
    }
    let fallback = NaiveTime::from_hms_opt(9, 30, 0).expect("valid");
    (fallback, "09:30:00".to_string())
}

pub(super) fn parse_dec(raw: &str) -> Decimal {
    let s = clean_cell(raw).replace(',', "");
    if s.is_empty() || s == "--" || s == "-" {
        return Decimal::ZERO;
    }
    Decimal::from_str(&s).unwrap_or(Decimal::ZERO)
}

pub(super) fn parse_i64_qty(raw: &str) -> i64 {
    parse_dec(raw).trunc().to_i64().unwrap_or(0)
}

pub(super) fn parse_ledger_rows(ledger_text: &str) -> Result<Vec<ParsedRow>> {
    let lines: Vec<&str> = ledger_text
        .lines()
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| !l.trim().is_empty())
        .collect();
    if lines.len() < 2 {
        return Err(DomainError::invalid(
            "ledger_text",
            "交割单为空或缺少数据行（至少需要表头和 1 条成交记录）",
        ));
    }

    let delim = if lines[0].contains('\t') { '\t' } else { ',' };
    let header: Vec<String> = split_delim_line(lines[0], delim)
        .into_iter()
        .map(|s| clean_cell(&s))
        .collect();
    let col_idx = |names: &[&str]| -> Option<usize> {
        for n in names {
            if let Some(pos) = header.iter().position(|h| h == n) {
                return Some(pos);
            }
        }
        None
    };

    let idx_date = col_idx(&["成交日期", "发生日期", "日期"]).ok_or_else(|| {
        DomainError::invalid(
            "ledger_text",
            "无法识别交割单表头：未找到「成交日期」列（请确认导出文件未损坏）",
        )
    })?;
    let idx_op = col_idx(&["操作", "业务名称", "买卖标志"]).ok_or_else(|| {
        DomainError::invalid("ledger_text", "无法识别交割单表头：未找到「操作」列")
    })?;
    let idx_time = col_idx(&["成交时间", "时间"]);
    let idx_code = col_idx(&["证券代码", "股票代码"]);
    let idx_name = col_idx(&["证券名称", "股票名称"]);
    let idx_qty = col_idx(&["成交数量", "发生数量"]);
    let idx_price = col_idx(&["成交均价", "成交价格"]);
    let idx_amt = col_idx(&["成交金额"]);
    let idx_cash = col_idx(&["发生金额", "清算金额"]);
    let idx_comm = col_idx(&["手续费", "佣金"]);
    let idx_stamp = col_idx(&["印花税"]);
    let idx_other = col_idx(&["其他杂费", "过户费"]);
    let idx_bal = col_idx(&["股票余额", "股份余额", "余额"]);
    let idx_contract = col_idx(&["合同编号", "委托编号", "成交编号"]);

    let mut rows = Vec::with_capacity(lines.len() - 1);
    for (orig_idx, line) in lines[1..].iter().enumerate() {
        let cols: Vec<String> = split_delim_line(line, delim);
        let get = |opt: Option<usize>| -> &str {
            opt.and_then(|i| cols.get(i).map(String::as_str))
                .unwrap_or("")
        };
        let Some(date) = parse_date(get(Some(idx_date))) else {
            continue;
        };
        let (time, time_str) = parse_time(get(idx_time));
        let op = clean_cell(get(Some(idx_op)));
        let code = normalize_stock_code(get(idx_code));
        let name = clean_cell(get(idx_name));
        let qty = parse_i64_qty(get(idx_qty)).abs();
        let price = parse_dec(get(idx_price));
        let amt = parse_dec(get(idx_amt)).abs();
        let cash_delta = parse_dec(get(idx_cash));
        let comm = parse_dec(get(idx_comm)).abs();
        let stamp = parse_dec(get(idx_stamp)).abs();
        let other_fee = parse_dec(get(idx_other)).abs();
        let bal_col = parse_i64_qty(get(idx_bal));
        let contract = {
            let c = clean_cell(get(idx_contract));
            if c.is_empty() {
                format!("row-{orig_idx}")
            } else {
                c
            }
        };

        rows.push(ParsedRow {
            orig_idx,
            date,
            time,
            time_str,
            code,
            name,
            op,
            qty,
            price,
            amt,
            cash_delta,
            comm,
            stamp,
            other_fee,
            bal_col,
            contract,
        });
    }

    if rows.is_empty() {
        return Err(DomainError::invalid(
            "ledger_text",
            "未解析到任何有效成交日期记录",
        ));
    }

    // Broker exports list days ascending, intraday executions descending; sort strictly chronologically.
    rows.sort_by(|a, b| {
        a.date
            .cmp(&b.date)
            .then_with(|| a.time.cmp(&b.time))
            .then_with(|| b.orig_idx.cmp(&a.orig_idx))
    });
    Ok(rows)
}

pub(super) fn is_buy_op(op: &str) -> bool {
    matches!(
        op,
        "证券买入" | "买入" | "担保品买入" | "融资买入" | "买券还券"
    )
}

pub(super) fn is_sell_op(op: &str) -> bool {
    matches!(
        op,
        "证券卖出" | "卖出" | "担保品卖出" | "卖券还款" | "融券卖出"
    )
}

pub(super) fn is_bonus_or_split_op(op: &str) -> bool {
    op.contains("红股")
        || op.contains("送股")
        || op.contains("转增")
        || op.contains("配股上市")
        || op.contains("股份转入")
        || op.contains("除权")
}

pub(super) fn is_dividend_op(op: &str) -> bool {
    (op.contains("红利") || op.contains("股息")) && !op.contains("红股")
}

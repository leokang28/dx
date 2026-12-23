//! Major broad-market & style-compass index quote extraction for Stage 1 MarketPulse.
use crate::domain::{
    daily_brief::{MajorIndexQuote, round_opt, round6},
    market_catalog::IndexDailyBar,
};
use chrono::NaiveDate;
use std::collections::HashMap;

pub(super) struct MajorIndicesOutput {
    pub major_indices: Vec<MajorIndexQuote>,
    pub csi_all_ret: Option<f64>,
    pub csi300_ret: Option<f64>,
    pub gz2000_ret: Option<f64>,
    pub dividend_ret: Option<f64>,
}

pub(super) fn collect_major_indices(
    market_session_date: NaiveDate,
    t0_pos: usize,
    open_days: &[NaiveDate],
    index_bars: &HashMap<String, HashMap<NaiveDate, IndexDailyBar>>,
    eq_mean: Option<f64>,
) -> MajorIndicesOutput {
    let major_specs = [
        ("000001.SH", "上证指数"),
        ("000300.SH", "沪深300"),
        ("399006.SZ", "创业板指"),
        ("000688.SH", "科创50"),
        ("000852.SH", "中证1000"),
        ("399303.SZ", "国证2000"),
        ("000922.CSI", "中证红利"),
        ("000985.CSI", "中证全指"),
    ];
    let mut major_indices = Vec::new();
    let mut csi_all_ret = eq_mean;
    let mut csi300_ret = None;
    let mut gz2000_ret = None;
    let mut dividend_ret = None;
    for (code, name) in major_specs {
        if let Some(imap) = index_bars.get(code)
            && let Some(cur) = imap.get(&market_session_date)
            && let Some(c1) = cur.valid_close()
        {
            let dret = if t0_pos > 0 {
                imap.get(&open_days[t0_pos - 1])
                    .and_then(|p| p.valid_close())
                    .map(|c0| (c1 / c0) - 1.0)
            } else {
                None
            };
            if code == "000985.CSI" && dret.is_some() {
                csi_all_ret = dret;
            }
            if code == "000300.SH" {
                csi300_ret = dret;
            }
            if code == "399303.SZ" {
                gz2000_ret = dret;
            }
            if code == "000922.CSI" {
                dividend_ret = dret;
            }
            major_indices.push(MajorIndexQuote {
                code: code.into(),
                name: name.into(),
                close: round6(c1),
                daily_ret: round_opt(dret),
                amount_billion_cny: if cur.amount.is_finite() && cur.amount > 0.0 {
                    Some(round6(cur.amount / 1e8))
                } else {
                    None
                },
            });
        }
    }
    MajorIndicesOutput {
        major_indices,
        csi_all_ret,
        csi300_ret,
        gz2000_ret,
        dividend_ret,
    }
}

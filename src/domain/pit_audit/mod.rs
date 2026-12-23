//! Runtime causal Point-in-Time (PIT) audit engine (`dx audit-pit`).
//!
//! Verifies mathematically that post-close brief computation (`build_daily_linkage_brief`)
//! is strictly causal and deterministic at sampled historical cutoffs:
//!   1. `Truncate`: drops all market bars, index bars, trading days, news, and enrichments
//!      strictly after `cutoff_date` / `as_of(cutoff_date)` and asserts byte-identical
//!      `content_hash` vs. running on the full multi-day dataset.
//!   2. `Perturb`: keeps the full future rows but scales all future OHLC/amount/volume/index
//!      values by `(1.5 + 0.03 * step)` and mutates future news text/levels, asserting
//!      byte-identical `content_hash`.
//!   3. `Repeat` (control): triggered whenever `Truncate` or `Perturb` diverges, re-running
//!      the unmodified baseline inputs to distinguish genuine `FutureLeakDetected` from
//!      `NonDeterministic` statefulness.
use crate::domain::{
    daily_brief::{DailyLinkageBrief, build_daily_linkage_brief},
    error::Result,
    market_catalog::{
        CompactDailyBar, ConceptBoardDef, EnrichedNewsArticle, IndexDailyBar, SecurityMeta,
    },
    news_enrichment::NewsEnrichmentRecord,
};
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PitAuditKind {
    Truncate,
    Perturb,
    Repeat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PitAuditVerdict {
    Clean,
    FutureLeakDetected,
    NonDeterministic,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PitCutoffCheck {
    pub cutoff_date: NaiveDate,
    pub kind: PitAuditKind,
    pub passed: bool,
    pub baseline_hash: String,
    pub actual_hash: String,
    pub note: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PitAuditReport {
    pub verdict: PitAuditVerdict,
    pub cutoffs_checked: Vec<NaiveDate>,
    pub checks: Vec<PitCutoffCheck>,
    pub summary: String,
}

/// Complete multi-day dataset consumed by a PIT causal audit.
#[derive(Clone)]
pub struct PitAuditDataset {
    pub open_days: Vec<NaiveDate>,
    pub securities: Vec<SecurityMeta>,
    pub bars_by_sec: HashMap<String, HashMap<NaiveDate, CompactDailyBar>>,
    pub index_bars: HashMap<String, HashMap<NaiveDate, IndexDailyBar>>,
    pub cls_boards: Vec<ConceptBoardDef>,
    pub articles: Vec<EnrichedNewsArticle>,
    pub enrichments: HashMap<String, NewsEnrichmentRecord>,
}

pub(super) fn shanghai_2100(d: NaiveDate) -> DateTime<Utc> {
    chrono_tz::Asia::Shanghai
        .from_local_datetime(&d.and_hms_opt(21, 0, 0).expect("valid time"))
        .single()
        .expect("shanghai 21:00")
        .with_timezone(&Utc)
}

fn select_cutoff_indices(n_days: usize, max_cutoffs: usize) -> Vec<usize> {
    // Require at least 6 warmup days before cutoff and at least 2 future days after cutoff.
    if n_days < 9 || max_cutoffs == 0 {
        return Vec::new();
    }
    let lo = 6usize;
    let hi = n_days - 3;
    if lo > hi {
        return Vec::new();
    }
    let span = hi - lo;
    if max_cutoffs == 1 || span == 0 {
        return vec![(lo + hi) / 2];
    }
    let count = max_cutoffs.min(span + 1);
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let idx = lo + (span * i) / (count - 1);
        if out.last().copied() != Some(idx) {
            out.push(idx);
        }
    }
    out
}

fn truncate_dataset(
    ds: &PitAuditDataset,
    cutoff_date: NaiveDate,
    as_of: DateTime<Utc>,
) -> PitAuditDataset {
    let open_days = ds
        .open_days
        .iter()
        .copied()
        .filter(|&d| d <= cutoff_date)
        .collect();
    let bars_by_sec = ds
        .bars_by_sec
        .iter()
        .map(|(code, m)| {
            let filtered = m
                .iter()
                .filter(|&(&d, _)| d <= cutoff_date)
                .map(|(&d, b)| (d, *b))
                .collect();
            (code.clone(), filtered)
        })
        .collect();
    let index_bars = ds
        .index_bars
        .iter()
        .map(|(code, m)| {
            let filtered = m
                .iter()
                .filter(|&(&d, _)| d <= cutoff_date)
                .map(|(&d, b)| (d, *b))
                .collect();
            (code.clone(), filtered)
        })
        .collect();
    let articles = ds
        .articles
        .iter()
        .filter(|a| a.published_at <= as_of)
        .cloned()
        .collect();
    let enrichments = ds
        .enrichments
        .iter()
        .filter(|(_, rec)| rec.published_at <= as_of)
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();

    PitAuditDataset {
        open_days,
        securities: ds.securities.clone(),
        bars_by_sec,
        index_bars,
        cls_boards: ds.cls_boards.clone(),
        articles,
        enrichments,
    }
}

fn perturb_dataset(
    ds: &PitAuditDataset,
    cutoff_date: NaiveDate,
    as_of: DateTime<Utc>,
) -> PitAuditDataset {
    let mut day_rank: HashMap<NaiveDate, usize> = HashMap::new();
    let mut step = 0usize;
    for &d in &ds.open_days {
        if d > cutoff_date {
            step += 1;
            day_rank.insert(d, step);
        }
    }

    let bars_by_sec = ds
        .bars_by_sec
        .iter()
        .map(|(code, m)| {
            let mutated = m
                .iter()
                .map(|(&d, b)| {
                    if let Some(&k) = day_rank.get(&d) {
                        let s = 1.5 + 0.03 * (k as f64);
                        let mut nb = *b;
                        nb.open *= s;
                        nb.high *= s;
                        nb.low *= s;
                        nb.close *= s;
                        nb.amount *= s;
                        nb.volume = ((nb.volume as f64) * s).round().max(1.0) as i64;
                        nb.turnover = nb.turnover.map(|v| v * s);
                        nb.float_cap_cny = nb.float_cap_cny.map(|v| v * s);
                        (d, nb)
                    } else {
                        (d, *b)
                    }
                })
                .collect();
            (code.clone(), mutated)
        })
        .collect();

    let index_bars = ds
        .index_bars
        .iter()
        .map(|(code, m)| {
            let mutated = m
                .iter()
                .map(|(&d, b)| {
                    if let Some(&k) = day_rank.get(&d) {
                        let s = 1.5 + 0.03 * (k as f64);
                        let mut nb = *b;
                        nb.open *= s;
                        nb.high *= s;
                        nb.low *= s;
                        nb.close *= s;
                        nb.amount *= s;
                        nb.volume = ((nb.volume as f64) * s).round().max(1.0) as i64;
                        (d, nb)
                    } else {
                        (d, *b)
                    }
                })
                .collect();
            (code.clone(), mutated)
        })
        .collect();

    let articles = ds
        .articles
        .iter()
        .map(|a| {
            if a.published_at > as_of {
                let mut na = a.clone();
                na.title = format!("[FUTURE_PERTURBED] {}", na.title);
                na.content = format!("国务院重磅发布未来扰动测试数据 {}", na.content);
                na.level = "A".into();
                na
            } else {
                a.clone()
            }
        })
        .collect();

    let enrichments = ds
        .enrichments
        .iter()
        .map(|(k, v)| {
            if v.published_at > as_of {
                let mut nv = v.clone();
                nv.title = format!("[FUTURE_PERTURBED] {}", nv.title);
                nv.level = "A".into();
                (k.clone(), nv)
            } else {
                (k.clone(), v.clone())
            }
        })
        .collect();

    PitAuditDataset {
        open_days: ds.open_days.clone(),
        securities: ds.securities.clone(),
        bars_by_sec,
        index_bars,
        cls_boards: ds.cls_boards.clone(),
        articles,
        enrichments,
    }
}

/// Generic causal auditor: runs `eval(dataset, cutoff_date, as_of) -> hash` across selected
/// cutoffs with `Truncate`, `Perturb`, and (on mismatch) `Repeat` control checks.
pub fn audit_causal_hash<F>(
    ds: &PitAuditDataset,
    max_cutoffs: usize,
    mut eval_hash: F,
) -> Result<PitAuditReport>
where
    F: FnMut(&PitAuditDataset, NaiveDate, DateTime<Utc>) -> Result<String>,
{
    let indices = select_cutoff_indices(ds.open_days.len(), max_cutoffs);
    let mut cutoffs_checked = Vec::with_capacity(indices.len());
    let mut checks = Vec::new();
    let mut any_mismatch = false;

    for idx in indices {
        let cutoff_date = ds.open_days[idx];
        let as_of = shanghai_2100(cutoff_date);
        cutoffs_checked.push(cutoff_date);

        let base_hash = eval_hash(ds, cutoff_date, as_of)?;

        let trunc_ds = truncate_dataset(ds, cutoff_date, as_of);
        let trunc_hash = eval_hash(&trunc_ds, cutoff_date, as_of)?;
        let trunc_ok = trunc_hash == base_hash;
        if !trunc_ok {
            any_mismatch = true;
        }
        checks.push(PitCutoffCheck {
            cutoff_date,
            kind: PitAuditKind::Truncate,
            passed: trunc_ok,
            baseline_hash: base_hash.clone(),
            actual_hash: trunc_hash,
            note: if trunc_ok {
                "strictly invariant when all future bars/news > cutoff are removed".into()
            } else {
                "content_hash changed when future data > cutoff was truncated".into()
            },
        });

        let pert_ds = perturb_dataset(ds, cutoff_date, as_of);
        let pert_hash = eval_hash(&pert_ds, cutoff_date, as_of)?;
        let pert_ok = pert_hash == base_hash;
        if !pert_ok {
            any_mismatch = true;
        }
        checks.push(PitCutoffCheck {
            cutoff_date,
            kind: PitAuditKind::Perturb,
            passed: pert_ok,
            baseline_hash: base_hash.clone(),
            actual_hash: pert_hash,
            note: if pert_ok {
                "strictly invariant when all future bars/news > cutoff are perturbed".into()
            } else {
                "content_hash changed when future data > cutoff was perturbed".into()
            },
        });
    }

    let verdict = if !any_mismatch {
        PitAuditVerdict::Clean
    } else if let Some(&first_cutoff) = cutoffs_checked.first() {
        let as_of = shanghai_2100(first_cutoff);
        let r1 = eval_hash(ds, first_cutoff, as_of)?;
        let r2 = eval_hash(ds, first_cutoff, as_of)?;
        let deterministic = r1 == r2;
        checks.push(PitCutoffCheck {
            cutoff_date: first_cutoff,
            kind: PitAuditKind::Repeat,
            passed: deterministic,
            baseline_hash: r1,
            actual_hash: r2,
            note: if deterministic {
                "baseline is deterministic -> mismatch proves genuine future-data leakage".into()
            } else {
                "identical baseline inputs yielded different hashes -> non-deterministic engine"
                    .into()
            },
        });
        if deterministic {
            PitAuditVerdict::FutureLeakDetected
        } else {
            PitAuditVerdict::NonDeterministic
        }
    } else {
        PitAuditVerdict::Clean
    };

    let passed_n = checks.iter().filter(|c| c.passed).count();
    let total_n = checks.len();
    let summary = match verdict {
        PitAuditVerdict::Clean => format!(
            "PIT causal audit CLEAN: {passed_n}/{total_n} truncate+perturb checks passed across {} cutoffs",
            cutoffs_checked.len()
        ),
        PitAuditVerdict::FutureLeakDetected => format!(
            "PIT causal audit FAILED (future_leak_detected): {passed_n}/{total_n} checks passed"
        ),
        PitAuditVerdict::NonDeterministic => format!(
            "PIT causal audit FAILED (non_deterministic): {passed_n}/{total_n} checks passed"
        ),
    };

    Ok(PitAuditReport {
        verdict,
        cutoffs_checked,
        checks,
        summary,
    })
}

/// Return the first JSON path where two values differ (useful for diagnosing PIT / determinism diffs).
pub fn first_json_diff(a: &serde_json::Value, b: &serde_json::Value, path: &str) -> Option<String> {
    if a == b {
        return None;
    }
    match (a, b) {
        (serde_json::Value::Object(ma), serde_json::Value::Object(mb)) => {
            let mut keys: Vec<&str> = ma.keys().chain(mb.keys()).map(String::as_str).collect();
            keys.sort_unstable();
            keys.dedup();
            for k in keys {
                let sub = if path.is_empty() {
                    k.to_string()
                } else {
                    format!("{path}.{k}")
                };
                match (ma.get(k), mb.get(k)) {
                    (Some(va), Some(vb)) => {
                        if let Some(d) = first_json_diff(va, vb, &sub) {
                            return Some(d);
                        }
                    }
                    (va, vb) => return Some(format!("{sub}: {va:?} vs {vb:?}")),
                }
            }
            None
        }
        (serde_json::Value::Array(aa), serde_json::Value::Array(ab)) => {
            if aa.len() != ab.len() {
                return Some(format!("{path}.len: {} vs {}", aa.len(), ab.len()));
            }
            for (i, (va, vb)) in aa.iter().zip(ab.iter()).enumerate() {
                let sub = format!("{path}[{i}]");
                if let Some(d) = first_json_diff(va, vb, &sub) {
                    return Some(d);
                }
            }
            None
        }
        _ => Some(format!("{path}: {a} vs {b}")),
    }
}

/// Audit `build_daily_linkage_brief` directly on a `PitAuditDataset`.
pub fn audit_daily_brief_pit(ds: &PitAuditDataset, max_cutoffs: usize) -> Result<PitAuditReport> {
    audit_causal_hash(ds, max_cutoffs, |cur, cutoff_date, as_of| {
        let brief: DailyLinkageBrief = build_daily_linkage_brief(
            cutoff_date,
            cutoff_date,
            as_of,
            &cur.open_days,
            cur.securities.clone(),
            &cur.bars_by_sec,
            &cur.index_bars,
            cur.cls_boards.clone(),
            &cur.articles,
            &cur.enrichments,
        )?;
        Ok(brief.content_hash)
    })
}

/// Build a realistic self-contained 16-session A-share synthetic dataset (zero external DB
/// required) covering limit-ups, multi-board leaders, daytime/evening news, and RAG enrichments.
mod synthetic;
#[cfg(test)]
mod tests;

pub use synthetic::{build_synthetic_pit_dataset, run_synthetic_pit_audit};

//! Core market catalog DTOs and bi-temporal concept member lifecycle helpers.
use crate::domain::error::{DomainError, Result};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

pub fn exchange_for_code(code: &str) -> Result<&'static str> {
    let (number, suffix) = code
        .split_once('.')
        .ok_or_else(|| DomainError::invalid("code", "expected six digits and exchange suffix"))?;
    if number.len() != 6 || !number.bytes().all(|b| b.is_ascii_digit()) {
        return Err(DomainError::invalid(
            "code",
            "expected six digits and exchange suffix",
        ));
    }
    match suffix {
        "SH" => Ok("SSE"),
        "SZ" => Ok("SZSE"),
        "BJ" => Ok("BSE"),
        _ => Err(DomainError::invalid("code", "unsupported exchange suffix")),
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SecurityMeta {
    pub code: String,
    pub name: String,
    pub exchange: String,
    pub industry: String,
    pub status: String,
    pub list_date: Option<NaiveDate>,
    pub delist_date: Option<NaiveDate>,
}

#[derive(Clone, Copy, Debug)]
pub struct CompactDailyBar {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub adj_factor: f64,
    pub volume: i64,
    pub amount: f64,
    pub turnover: Option<f64>,
    /// Circulating market capitalization in CNY (`floatcapital` from `stock_daily`), when observed.
    pub float_cap_cny: Option<f64>,
}

impl CompactDailyBar {
    pub fn adj_close(&self) -> Option<f64> {
        if self.close.is_finite()
            && self.close > 0.0
            && self.adj_factor.is_finite()
            && self.adj_factor > 0.0
        {
            Some(self.close * self.adj_factor)
        } else {
            None
        }
    }

    pub fn adj_open(&self) -> Option<f64> {
        if self.open.is_finite()
            && self.open > 0.0
            && self.adj_factor.is_finite()
            && self.adj_factor > 0.0
        {
            Some(self.open * self.adj_factor)
        } else {
            None
        }
    }

    pub fn is_traded(&self) -> bool {
        self.volume > 0 && self.adj_close().is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectorTrack {
    ClsConcept,
    SwIndustry,
}

impl SectorTrack {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ClsConcept => "cls_concept",
            Self::SwIndustry => "sw_industry",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConceptMemberInfo {
    pub code: String,
    pub name: String,
    #[serde(default)]
    pub is_core: bool,
    #[serde(default)]
    pub weight: i32,
    #[serde(default)]
    pub assoc_desc: String,
}

/// Stored representation of a concept board constituent inside `cls_concept_board.members` JSONB
/// with optional bi-temporal lifecycle metadata (RFC-0009 §2.2). Backward compatible with legacy
/// entries that omit lifecycle timestamps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredConceptMember {
    #[serde(flatten)]
    pub info: ConceptMemberInfo,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_seen_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed_at: Option<DateTime<Utc>>,
}

impl StoredConceptMember {
    /// Returns true if the member is currently active (`removed_at` is absent).
    pub fn is_active(&self) -> bool {
        self.removed_at.is_none()
    }

    /// Point-in-time membership predicate (RFC-0009 §2.2 rule 5):
    /// `(first_seen_at IS NULL OR first_seen_at <= as_of) AND (removed_at IS NULL OR removed_at > as_of)`.
    pub fn is_active_as_of(&self, as_of: DateTime<Utc>) -> bool {
        let seen_ok = self.first_seen_at.is_none_or(|t| t <= as_of);
        let not_removed = self.removed_at.is_none_or(|t| t > as_of);
        seen_ok && not_removed
    }
}

/// Maximum number of archived (`removed_at IS NOT NULL`) historical members retained per board
/// to keep JSONB storage strictly bounded over multi-year operation.
const MAX_REMOVED_MEMBERS_ARCHIVE: usize = 200;

/// Normalize and merge incoming constituent snapshots with previously stored bi-temporal members.
/// - Newly seen members receive `first_seen_at = captured_at`, `last_seen_at = captured_at`, `removed_at = None`.
/// - Retained members preserve their existing `first_seen_at` (including `None` for pre-lifecycle rows),
///   refresh `last_seen_at = captured_at`, and clear `removed_at` if previously removed.
/// - Previously active members absent from `incoming` receive `removed_at = captured_at`.
pub fn merge_concept_members_lifecycle(
    existing: &[StoredConceptMember],
    incoming: &[ConceptMemberInfo],
    captured_at: DateTime<Utc>,
) -> Vec<StoredConceptMember> {
    let mut prev_by_code: HashMap<String, &StoredConceptMember> =
        HashMap::with_capacity(existing.len());
    for m in existing {
        prev_by_code.insert(m.info.code.trim().to_ascii_uppercase(), m);
    }

    // Deduplicate incoming members deterministically by normalized security code.
    let mut incoming_dedup: BTreeMap<String, ConceptMemberInfo> = BTreeMap::new();
    for m in incoming {
        let norm_code = m.code.trim().to_ascii_uppercase();
        if norm_code.is_empty() {
            continue;
        }
        let mut clean = m.clone();
        clean.code = norm_code.clone();
        clean.name = clean.name.trim().to_string();
        clean.assoc_desc = clean.assoc_desc.trim().to_string();
        incoming_dedup
            .entry(norm_code)
            .and_modify(|cur| {
                cur.is_core |= clean.is_core;
                if clean.weight > cur.weight {
                    cur.weight = clean.weight;
                }
                if cur.name.is_empty() && !clean.name.is_empty() {
                    cur.name = clean.name.clone();
                }
                if cur.assoc_desc.is_empty() && !clean.assoc_desc.is_empty() {
                    cur.assoc_desc = clean.assoc_desc.clone();
                }
            })
            .or_insert(clean);
    }

    let mut active_out: Vec<StoredConceptMember> = Vec::with_capacity(incoming_dedup.len());
    for (norm_code, info) in &incoming_dedup {
        if let Some(prev) = prev_by_code.get(norm_code) {
            active_out.push(StoredConceptMember {
                info: info.clone(),
                first_seen_at: prev.first_seen_at,
                last_seen_at: Some(captured_at),
                removed_at: None,
            });
        } else {
            active_out.push(StoredConceptMember {
                info: info.clone(),
                first_seen_at: Some(captured_at),
                last_seen_at: Some(captured_at),
                removed_at: None,
            });
        }
    }
    active_out.sort_by(|a, b| {
        b.info
            .is_core
            .cmp(&a.info.is_core)
            .then_with(|| b.info.weight.cmp(&a.info.weight))
            .then_with(|| a.info.code.cmp(&b.info.code))
    });

    let mut removed_out: Vec<StoredConceptMember> = Vec::new();
    for prev in existing {
        let norm_code = prev.info.code.trim().to_ascii_uppercase();
        if incoming_dedup.contains_key(&norm_code) {
            continue;
        }
        let mut archived = prev.clone();
        archived.info.code = norm_code;
        if archived.removed_at.is_none() {
            archived.removed_at = Some(captured_at);
        }
        removed_out.push(archived);
    }
    // Keep most recently removed entries first, tie-break by code, then bound archive size.
    removed_out.sort_by(|a, b| {
        b.removed_at
            .cmp(&a.removed_at)
            .then_with(|| a.info.code.cmp(&b.info.code))
    });
    removed_out.truncate(MAX_REMOVED_MEMBERS_ARCHIVE);

    active_out.extend(removed_out);
    active_out
}

/// Filter stored concept members to active constituents, either currently (`as_of = None`)
/// or at a specific PIT timestamp (`as_of = Some(ts)`).
pub fn filter_active_members(
    stored: Vec<StoredConceptMember>,
    as_of: Option<DateTime<Utc>>,
) -> Vec<ConceptMemberInfo> {
    stored
        .into_iter()
        .filter(|m| match as_of {
            Some(ts) => m.is_active_as_of(ts),
            None => m.is_active(),
        })
        .map(|m| m.info)
        .collect()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConceptBoardDef {
    pub board_code: String,
    pub board_name: String,
    pub track: SectorTrack,
    pub members: Vec<ConceptMemberInfo>,
    /// Official index code if available (e.g. `801080.SL` for Shenwan Electronics).
    pub official_index_code: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EnrichedNewsArticle {
    pub public_id: String,
    pub source: String,
    pub published_at: DateTime<Utc>,
    pub title: String,
    pub content: String,
    pub level: String,
    pub primary_topic: String,
}

#[derive(Clone, Copy, Debug)]
pub struct IndexDailyBar {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: i64,
    pub amount: f64,
}

impl IndexDailyBar {
    pub fn valid_close(&self) -> Option<f64> {
        if self.close.is_finite() && self.close > 0.0 {
            Some(self.close)
        } else {
            None
        }
    }
}

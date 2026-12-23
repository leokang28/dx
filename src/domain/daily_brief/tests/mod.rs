mod basics_and_heat;
mod capacity_and_stages;
mod catalyst_and_echelon;
mod causal_attribution;
mod charter;
mod darkline_and_union;
mod policy_overrides;
mod theme_attribution;
mod traps_and_sentiment;
mod watchlist;

use super::*;
use crate::domain::{
    market_catalog::{
        CompactDailyBar, ConceptBoardDef, ConceptMemberInfo, EnrichedNewsArticle, IndexDailyBar,
        SectorTrack, SecurityMeta,
    },
    microstructure::StockMicrostructure,
    news_enrichment::{MatchMethod, NewsEnrichmentRecord},
    news_scoring::{AuthorityTier, classify_news_signal},
};
use chrono::{Datelike, NaiveDate, TimeZone, Utc};
use std::collections::{BTreeSet, HashMap};

fn sample_days() -> Vec<NaiveDate> {
    let mut out = Vec::new();
    let mut d = NaiveDate::from_ymd_opt(2026, 11, 2).unwrap();
    while out.len() < 26 {
        if d.weekday() != chrono::Weekday::Sat && d.weekday() != chrono::Weekday::Sun {
            out.push(d);
        }
        d = d.succ_opt().unwrap();
    }
    out
}

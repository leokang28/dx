//! Local concept catalog integrity/freshness and read-only upstream market DB contract checks.
use super::{VerifyCheckItem, VerifyCheckStatus};
use crate::{
    domain::market_catalog::{StoredConceptMember, exchange_for_code},
    infrastructure::{
        http_client::redact_secrets,
        market_provider::MarketSqlProfile,
        ports::CapabilityId,
        source_database::{connect_readonly, market_options_with_escape},
    },
};
use chrono::{DateTime, Duration as ChronoDuration, NaiveDate, Utc};
use sqlx::{PgPool, Row};
use std::path::Path;

pub async fn verify_concept_catalog_db(pool: &PgPool, stale_after_hours: u64) -> VerifyCheckItem {
    let rows = match sqlx::query(
        "SELECT board_code, members, updated_at
         FROM cls_concept_board
         WHERE is_thematic_concept",
    )
    .fetch_all(pool)
    .await
    {
        Ok(r) => r,
        Err(e) => {
            return VerifyCheckItem {
                domain: "concept_catalog".into(),
                capability: CapabilityId::ConceptCatalog.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: format!(
                    "failed to query cls_concept_board: {}",
                    redact_secrets(&e.to_string())
                ),
            };
        }
    };

    if rows.is_empty() {
        return VerifyCheckItem {
            domain: "concept_catalog".into(),
            capability: CapabilityId::ConceptCatalog.as_str().into(),
            status: VerifyCheckStatus::Fail,
            detail: "cls_concept_board contains 0 thematic boards (run `dx concepts-import` first)"
                .into(),
        };
    }

    let mut max_updated: Option<DateTime<Utc>> = None;
    let mut invalid_codes: Vec<String> = Vec::new();
    let mut active_members_total = 0usize;
    for row in &rows {
        let board_code: String = row.try_get("board_code").unwrap_or_default();
        let upd: DateTime<Utc> = row.try_get("updated_at").unwrap_or_else(|_| Utc::now());
        max_updated = Some(max_updated.map_or(upd, |prev| prev.max(upd)));
        let val: serde_json::Value = row.try_get("members").unwrap_or(serde_json::Value::Null);
        match serde_json::from_value::<Vec<StoredConceptMember>>(val) {
            Ok(members) => {
                for m in members {
                    if !m.is_active() {
                        continue;
                    }
                    active_members_total += 1;
                    if exchange_for_code(&m.info.code).is_err() && invalid_codes.len() < 5 {
                        invalid_codes.push(format!("{board_code}:{}", m.info.code));
                    }
                }
            }
            Err(_) => {
                return VerifyCheckItem {
                    domain: "concept_catalog".into(),
                    capability: CapabilityId::ConceptCatalog.as_str().into(),
                    status: VerifyCheckStatus::Fail,
                    detail: format!("board {board_code} has malformed members JSON"),
                };
            }
        }
    }

    if !invalid_codes.is_empty() {
        return VerifyCheckItem {
            domain: "concept_catalog".into(),
            capability: CapabilityId::ConceptCatalog.as_str().into(),
            status: VerifyCheckStatus::Fail,
            detail: format!(
                "invalid A-share member codes found: {}",
                invalid_codes.join(", ")
            ),
        };
    }

    let stale_cutoff = Utc::now() - ChronoDuration::hours(stale_after_hours as i64);
    if let Some(last) = max_updated
        && last < stale_cutoff
    {
        return VerifyCheckItem {
            domain: "concept_catalog".into(),
            capability: CapabilityId::ConceptCatalog.as_str().into(),
            status: VerifyCheckStatus::Warn,
            detail: format!(
                "{} thematic boards ({} active members), but catalog is stale (last updated {}, threshold {}h)",
                rows.len(),
                active_members_total,
                last.to_rfc3339(),
                stale_after_hours
            ),
        };
    }

    VerifyCheckItem {
        domain: "concept_catalog".into(),
        capability: CapabilityId::ConceptCatalog.as_str().into(),
        status: VerifyCheckStatus::Pass,
        detail: format!(
            "{} thematic boards ({} active members), all codes valid and fresh",
            rows.len(),
            active_members_total
        ),
    }
}

/// Verify upstream read-only market SQL contract (`tradingdays`, `stock_daily`, optional `stock_minute`).
pub async fn verify_market_db_contract(
    env_file: &Path,
    profile: MarketSqlProfile,
    legacy_dollar_escape: bool,
    minute_enabled: bool,
) -> VerifyCheckItem {
    let opts = match market_options_with_escape(env_file, legacy_dollar_escape) {
        Ok(o) => o,
        Err(e) => {
            return VerifyCheckItem {
                domain: "market_contract".into(),
                capability: CapabilityId::MarketDaily.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: format!(
                    "cannot parse market DB options from {}: {}",
                    env_file.display(),
                    redact_secrets(&e.to_string())
                ),
            };
        }
    };
    let pool = match connect_readonly(opts).await {
        Ok(p) => p,
        Err(e) => {
            return VerifyCheckItem {
                domain: "market_contract".into(),
                capability: CapabilityId::MarketDaily.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: format!(
                    "market DB connection failed: {}",
                    redact_secrets(&e.to_string())
                ),
            };
        }
    };

    let cal_check =
        sqlx::query_as::<_, (i64, Option<NaiveDate>)>(profile.verify_trading_days_probe_sql())
            .fetch_one(&pool)
            .await;
    let (cal_cnt, cal_max) = match cal_check {
        Ok(v) if v.0 > 0 => v,
        Ok(_) => {
            pool.close().await;
            return VerifyCheckItem {
                domain: "market_contract".into(),
                capability: CapabilityId::MarketDaily.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: format!(
                    "trading calendar ({}) returned 0 open trading days",
                    profile.as_str()
                ),
            };
        }
        Err(e) => {
            pool.close().await;
            return VerifyCheckItem {
                domain: "market_contract".into(),
                capability: CapabilityId::MarketDaily.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: format!(
                    "tradingdays query failed: {}",
                    redact_secrets(&e.to_string())
                ),
            };
        }
    };

    // Sample latest daily bar day for non-positive price/adj_factor or future dirty rows.
    let today_plus_1 = Utc::now().date_naive() + ChronoDuration::days(1);
    let bar_check =
        sqlx::query_as::<_, (Option<NaiveDate>, i64)>(profile.verify_stock_daily_probe_sql())
            .fetch_one(&pool)
            .await;
    let (latest_bar, bad_rows) = match bar_check {
        Ok(v) => v,
        Err(e) => {
            pool.close().await;
            return VerifyCheckItem {
                domain: "market_contract".into(),
                capability: CapabilityId::MarketDaily.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: format!(
                    "stock_daily probe failed: {}",
                    redact_secrets(&e.to_string())
                ),
            };
        }
    };
    if bad_rows > 0 {
        pool.close().await;
        return VerifyCheckItem {
            domain: "market_contract".into(),
            capability: CapabilityId::MarketDaily.as_str().into(),
            status: VerifyCheckStatus::Fail,
            detail: format!(
                "stock_daily contains {bad_rows} invalid rows (close<=0, adj_factor<=0 or amount<0)"
            ),
        };
    }
    if let Some(max_d) = latest_bar
        && max_d > today_plus_1
    {
        pool.close().await;
        return VerifyCheckItem {
            domain: "market_contract".into(),
            capability: CapabilityId::MarketDaily.as_str().into(),
            status: VerifyCheckStatus::Fail,
            detail: format!("stock_daily contains future date dirty data: {max_d}"),
        };
    }

    let mut note = format!(
        "tradingdays={cal_cnt} (cal_max={cal_max:?}), latest_bar={latest_bar:?}, 0 invalid daily bars"
    );
    let mut status = VerifyCheckStatus::Pass;
    if minute_enabled {
        let min_ok: Option<NaiveDate> = sqlx::query_scalar(profile.stock_minute_max_date_sql())
            .fetch_one(&pool)
            .await
            .ok()
            .flatten();
        if let Some(md) = min_ok {
            note.push_str(&format!(", stock_minute_max={md}"));
        } else {
            status = VerifyCheckStatus::Warn;
            note.push_str(", stock_minute empty/unavailable (will degrade to daily-only)");
        }
    }
    pool.close().await;
    VerifyCheckItem {
        domain: "market_contract".into(),
        capability: CapabilityId::MarketDaily.as_str().into(),
        status,
        detail: note,
    }
}

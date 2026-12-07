use crate::{
    application::error::Result,
    domain::{
        error::DomainError,
        record::{NormalizedRecord, Payload},
    },
};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

pub(super) async fn persist(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    record: &NormalizedRecord,
) -> Result<()> {
    match &record.fact {
        Payload::News(v) => {
            sqlx::query("INSERT INTO news_version(revision_id,title,body,title_only,body_version_id,backfilled,url,original_published_at,event_time) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)")
                .bind(id).bind(&v.title).bind(&v.body).bind(v.title_only).bind(&v.body_version_id).bind(v.backfilled).bind(&v.url).bind(v.original_published_at.at()).bind(v.event_time.at()).execute(&mut **tx).await?;
        }
        Payload::MarketBar(v) => {
            use crate::domain::record::{IntervalKind, PriceBasis};
            sqlx::query(
                "INSERT INTO security_identity(security_id) VALUES($1) ON CONFLICT DO NOTHING",
            )
            .bind(&v.security_id)
            .execute(&mut **tx)
            .await?;
            let (basis, factor) = match &v.price_basis {
                PriceBasis::Raw => ("raw", None),
                PriceBasis::Adjusted { factor_version } => ("adjusted", Some(factor_version)),
            };
            let unit = serde_json::to_value(&v.volume_unit).expect("enum serializes");
            sqlx::query("INSERT INTO market_bar_version(revision_id,security_id,exchange,session_date,interval_kind,interval_start,interval_end,price_basis,factor_version,open,high,low,close,volume,volume_unit,amount,currency,amount_multiplier) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10::text::numeric,$11::text::numeric,$12::text::numeric,$13::text::numeric,$14::text::numeric,$15,$16::text::numeric,$17,$18::text::numeric)")
                .bind(id).bind(&v.security_id).bind(&v.exchange).bind(v.session_date).bind(match v.interval_kind {IntervalKind::Daily=>"daily",IntervalKind::Minute=>"minute"})
                .bind(v.interval_start).bind(v.interval_end).bind(basis).bind(factor)
                .bind(v.open.to_string()).bind(v.high.to_string()).bind(v.low.to_string()).bind(v.close.to_string()).bind(v.volume.to_string()).bind(unit.as_str().expect("enum string"))
                .bind(v.amount.to_string()).bind(&v.amount_unit.currency).bind(v.amount_unit.multiplier.to_string()).execute(&mut **tx).await?;
        }
        Payload::Security(v) => {
            sqlx::query(
                "INSERT INTO security_identity(security_id) VALUES($1) ON CONFLICT DO NOTHING",
            )
            .bind(&v.security_id)
            .execute(&mut **tx)
            .await?;
            sqlx::query("INSERT INTO security_version(revision_id,security_id,code,exchange,security_type,board,listed,st,suspended,regime_reference,valid_from,valid_to) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)")
                .bind(id).bind(&v.security_id).bind(&v.code).bind(&v.exchange).bind(&v.security_type).bind(&v.board).bind(v.listed).bind(v.st).bind(v.suspended).bind(&v.regime_reference).bind(v.validity.valid_from).bind(v.validity.valid_to).execute(&mut **tx).await?;
        }
        Payload::Calendar(v) => {
            sqlx::query("INSERT INTO calendar_version(revision_id,exchange,session_date,timezone,is_open) VALUES($1,$2,$3,$4,$5)")
                .bind(id).bind(&v.exchange).bind(v.session_date).bind(&v.timezone).bind(v.is_open).execute(&mut **tx).await?;
            for (ordinal, session) in v.sessions.iter().enumerate() {
                sqlx::query("INSERT INTO calendar_session(revision_id,ordinal,starts_at,ends_at) VALUES($1,$2,$3,$4)").bind(id).bind(ordinal as i32).bind(session.start).bind(session.end).execute(&mut **tx).await?;
            }
        }
        Payload::SecurityRelation(v) => {
            if let Some(evidence_id) = v.evidence_revision_id {
                let exists: bool =
                    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM fact_revision WHERE id=$1)")
                        .bind(evidence_id)
                        .fetch_one(&mut **tx)
                        .await?;
                if !exists {
                    return Err(DomainError::invalid(
                        "evidence_revision_id",
                        "unknown evidence revision",
                    )
                    .into());
                }
            }
            sqlx::query(
                "INSERT INTO security_identity(security_id) VALUES($1) ON CONFLICT DO NOTHING",
            )
            .bind(&v.security_id)
            .execute(&mut **tx)
            .await?;
            let kind = serde_json::to_value(v.relation_type).expect("enum serializes");
            sqlx::query("INSERT INTO security_relation_version(revision_id,security_id,target,relation_type,valid_from,valid_to,evidence_revision_id,source_evidence) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
                .bind(id).bind(&v.security_id).bind(&v.target).bind(kind.as_str().expect("enum string")).bind(v.validity.valid_from).bind(v.validity.valid_to).bind(v.evidence_revision_id).bind(&v.source_evidence).execute(&mut **tx).await?;
        }
    }
    Ok(())
}

-- DX v2 Index-Only Performance Migration (zero new tables; strictly preserves 40-table model).
-- Eliminates multi-second TOAST decompression full scans when filtering/paginating
-- `dx.sector_study:*`, `dx.event_study:*`, `dx.daily_brief`, and `dx.news_enrichment`
-- inside `fact_version`.

CREATE INDEX IF NOT EXISTS fact_version_sector_events_outcome_idx
    ON fact_version (
        source,
        (normalized_evidence->>'track'),
        (normalized_evidence->>'outcome_tag'),
        (normalized_evidence->>'effective_session') DESC,
        logical_fact_id DESC
    )
    WHERE fact_kind = 'news' AND (normalized_evidence ? 'track');

CREATE INDEX IF NOT EXISTS fact_version_sector_events_track_idx
    ON fact_version (
        source,
        (normalized_evidence->>'track'),
        (normalized_evidence->>'effective_session') DESC,
        logical_fact_id DESC
    )
    WHERE fact_kind = 'news' AND (normalized_evidence ? 'track');

CREATE INDEX IF NOT EXISTS fact_version_event_cases_outcome_idx
    ON fact_version (
        source,
        (normalized_evidence->>'outcome_tag'),
        (normalized_evidence->>'effective_session') DESC,
        logical_fact_id DESC
    )
    WHERE fact_kind = 'news' AND (normalized_evidence ? 'case_key');

CREATE INDEX IF NOT EXISTS fact_version_event_cases_date_idx
    ON fact_version (
        source,
        (normalized_evidence->>'effective_session') DESC,
        logical_fact_id DESC
    )
    WHERE fact_kind = 'news' AND (normalized_evidence ? 'case_key');

CREATE INDEX IF NOT EXISTS fact_version_daily_brief_latest_idx
    ON fact_version (logical_fact_id DESC, ingested_at DESC)
    WHERE source = 'dx.daily_brief' AND fact_kind = 'calendar';

CREATE INDEX IF NOT EXISTS fact_version_news_enrichment_pub_idx
    ON fact_version (version_published_at, logical_fact_id, ingested_at DESC)
    WHERE source = 'dx.news_enrichment' AND fact_kind = 'news';

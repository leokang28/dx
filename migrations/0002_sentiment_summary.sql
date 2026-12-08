-- Lightweight scalar sentiment cycle summary stored inline on `daily_brief`
-- so 25-day Market Sentiment Cycle curves load in < 5ms without decompressing `brief_json`.

ALTER TABLE daily_brief
    ADD COLUMN IF NOT EXISTS sentiment_summary jsonb NOT NULL DEFAULT '{}'::jsonb
        CHECK (jsonb_typeof(sentiment_summary) = 'object');

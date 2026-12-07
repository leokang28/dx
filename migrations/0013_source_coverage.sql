-- Query exhaustion and upstream historical completeness are separate facts.
ALTER TABLE ingestion_batch ADD COLUMN coverage_limitation text
    CHECK (coverage_limitation IS NULL OR length(coverage_limitation) BETWEEN 1 AND 256);

-- Keep the registered comparison batch budget (128 MiB) distinct from the
-- request budget (8 MiB). JSONB text has the same 2x guard as the bounded reader.
-- Existing immutable rows, complete-registration checks and foreign keys stay.
ALTER TABLE comparison_input
 DROP CONSTRAINT comparison_input_canonical_bytes_check,
 ADD CONSTRAINT comparison_input_canonical_bytes_check
  CHECK(canonical_bytes BETWEEN 1 AND 134217728),
 DROP CONSTRAINT comparison_input_content_check,
 ADD CONSTRAINT comparison_input_content_check
  CHECK(jsonb_typeof(content)='object' AND octet_length(content::text)<=268435456);

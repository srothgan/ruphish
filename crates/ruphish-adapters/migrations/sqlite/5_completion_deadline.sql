-- Planned completion in UTC seconds. NULL never completes a campaign by itself, which keeps
-- existing campaigns unchanged. The revision counts operator edits, not delivery progress.

ALTER TABLE campaigns ADD COLUMN complete_by BIGINT;
ALTER TABLE campaigns ADD COLUMN revision BIGINT NOT NULL DEFAULT 1;

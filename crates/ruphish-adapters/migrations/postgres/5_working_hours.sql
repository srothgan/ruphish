-- Weekly sending hours of a launched campaign. NULL permits any time, which keeps existing
-- campaigns unchanged.

ALTER TABLE ruphish_campaign_policy ADD COLUMN working_hours TEXT COLLATE "C";

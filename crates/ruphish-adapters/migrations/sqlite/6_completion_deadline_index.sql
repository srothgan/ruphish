-- Finds campaigns whose completion is due without reading the others.

CREATE INDEX ruphish_campaign_deadline ON campaigns (complete_by, status);

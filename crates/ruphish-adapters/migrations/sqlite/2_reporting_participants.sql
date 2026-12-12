-- Ruphish 0.2.0. The provider event writer owns the webhook outbox, as on MySQL and
-- PostgreSQL, and campaign participants separate reporting identity from recipients.

DROP TRIGGER ruphish_event_insert;
DROP TRIGGER ruphish_event_delete;

ALTER TABLE ruphish_campaign_policy ADD COLUMN reporting_mode TEXT NOT NULL DEFAULT 'identified' CHECK (reporting_mode IN ('identified', 'pseudonymous'));
ALTER TABLE events ADD COLUMN participant_id INTEGER;

CREATE TABLE ruphish_participants (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  campaign_id INTEGER NOT NULL,
  reference TEXT NOT NULL CHECK (length(reference) = 32),
  UNIQUE (campaign_id, reference)
);

CREATE TABLE ruphish_participant_recipients (
  participant_id INTEGER PRIMARY KEY,
  result_id INTEGER NOT NULL UNIQUE
);

CREATE INDEX ruphish_events_participant ON events (participant_id, id);

-- Existing recipients become participants of their identified campaigns, allocated in a
-- random order per campaign. Each participant is first keyed by its recipient row to create
-- the association, then receives its random reference in this same transaction, so no
-- derived reference is ever committed. No temporary table or extra privilege is needed.
INSERT INTO ruphish_participants (campaign_id, reference)
SELECT campaign_id, printf('%032x', id)
FROM results
WHERE campaign_id IS NOT NULL
ORDER BY campaign_id, random();

INSERT INTO ruphish_participant_recipients (participant_id, result_id)
SELECT p.id, r.id
FROM results r
JOIN ruphish_participants p ON p.campaign_id = r.campaign_id AND p.reference = printf('%032x', r.id);

UPDATE ruphish_participants SET reference = lower(hex(randomblob(16)));

UPDATE events SET participant_id = (SELECT l.participant_id FROM ruphish_participant_recipients l WHERE l.result_id = events.recipient_id)
WHERE recipient_id IS NOT NULL;

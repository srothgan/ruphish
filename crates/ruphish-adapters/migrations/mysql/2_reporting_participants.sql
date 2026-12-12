-- Ruphish 0.2.0. Campaign participants separate reporting identity from recipients.
-- MySQL commits each DDL statement implicitly. Startup applies each schema statement
-- only if its object is absent, then runs the data section and records this version in
-- one transaction, then removes each superseded object still present, so an interrupted
-- upgrade resumes safely.

ALTER TABLE ruphish_campaign_policy ADD COLUMN reporting_mode VARCHAR(16) NOT NULL DEFAULT 'identified' CHECK (reporting_mode IN ('identified', 'pseudonymous'));

ALTER TABLE events ADD COLUMN participant_id BIGINT;

CREATE TABLE ruphish_participants (
  id BIGINT NOT NULL AUTO_INCREMENT,
  campaign_id BIGINT NOT NULL,
  reference VARCHAR(32) NOT NULL,
  PRIMARY KEY (id),
  UNIQUE KEY participant_reference (campaign_id, reference),
  CHECK (CHAR_LENGTH(reference) = 32)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_bin;

CREATE TABLE ruphish_participant_recipients (
  participant_id BIGINT NOT NULL,
  result_id BIGINT NOT NULL,
  PRIMARY KEY (participant_id),
  UNIQUE KEY participant_recipient (result_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_bin;

CREATE TABLE ruphish_participant_receipts (
  participant_id BIGINT NOT NULL,
  request_id VARCHAR(255) NOT NULL,
  event_id BIGINT,
  PRIMARY KEY (participant_id, request_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_bin;

CREATE INDEX ruphish_events_participant ON events (participant_id, id);
CREATE UNIQUE INDEX ruphish_events_participant_create_key ON events (campaign_id, participant_id, create_key);

-- A legacy event whose address matched no single recipient keeps that address as its only
-- identity. Recipient events are identified through their participant instead.
CREATE TABLE ruphish_legacy_event_attributions (
  event_id BIGINT NOT NULL,
  email VARCHAR(255) NOT NULL,
  PRIMARY KEY (event_id),
  CHECK (email <> '')
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_bin;

-- Event identity is resolved only here: a recipient through its participant link, and the
-- address of a legacy event that matched no single recipient through its attribution row.
CREATE OR REPLACE VIEW event_history AS SELECT
  e.id,
  e.campaign_id,
  COALESCE(r.email, a.email, '') AS email,
  e.time,
  CASE e.kind
    WHEN 'campaign_created' THEN 'Campaign Created'
    WHEN 'email_sent' THEN 'Email Sent'
    WHEN 'email_error' THEN 'Error Sending Email'
    WHEN 'email_opened' THEN 'Email Opened'
    WHEN 'link_clicked' THEN 'Clicked Link'
    WHEN 'form_submitted' THEN 'Submitted Data'
    WHEN 'email_reported' THEN 'Email Reported'
    WHEN 'delivery_reconciled' THEN 'Delivery reconciled'
    ELSE e.kind
  END AS message,
  e.metadata AS details,
  l.result_id AS recipient_id,
  e.participant_id,
  e.source,
  e.edited,
  e.revision,
  e.client
FROM events e
LEFT JOIN ruphish_participant_recipients l ON l.participant_id = e.participant_id
LEFT JOIN results r ON r.id = l.result_id
LEFT JOIN ruphish_legacy_event_attributions a ON a.event_id = e.id;

-- Data

-- Existing recipients become participants of their identified campaigns, allocated in a
-- random order per campaign. Each participant is first keyed by its recipient row to create
-- the association, then receives its random reference in this same transaction, so no
-- derived reference is ever committed. No temporary table or extra privilege is needed.
INSERT INTO ruphish_participants (campaign_id, reference)
SELECT campaign_id, LPAD(HEX(id), 32, '0')
FROM results
WHERE campaign_id IS NOT NULL
ORDER BY campaign_id, RAND();

INSERT INTO ruphish_participant_recipients (participant_id, result_id)
SELECT p.id, r.id
FROM results r
JOIN ruphish_participants p ON p.campaign_id = r.campaign_id AND p.reference = LPAD(HEX(r.id), 32, '0');

-- Submission receipts deduplicate per participant, so they never reference an audience row.
INSERT INTO ruphish_participant_receipts (participant_id, request_id, event_id)
SELECT l.participant_id, r.request_id, r.event_id
FROM ruphish_event_receipts r
JOIN ruphish_participant_recipients l ON l.result_id = r.result_id;

UPDATE ruphish_participants SET reference = LOWER(HEX(RANDOM_BYTES(16)));

UPDATE events e
JOIN ruphish_participant_recipients l ON l.result_id = e.recipient_id
SET e.participant_id = l.participant_id;

INSERT INTO ruphish_legacy_event_attributions (event_id, email)
SELECT id, email
FROM events
WHERE participant_id IS NULL AND email <> '';

-- Every recipient's delivery state is owned by ruphish_delivery. A recipient imported without
-- queued work receives the outcome its stored status records: accepted once sent or engaged,
-- failed after an error, and otherwise cancelled unsent work. Its due time is the stored send
-- date, or Go zero time when none is valid.
INSERT INTO ruphish_delivery (result_id, campaign_id, state, due)
SELECT r.id, r.campaign_id,
  CASE
    WHEN r.status IN ('Email Sent', 'Email Opened', 'Clicked Link', 'Submitted Data') THEN 'accepted'
    WHEN r.status = 'Error' THEN 'failed'
    ELSE 'cancelled'
  END,
  COALESCE(CASE WHEN r.send_date REGEXP '^[0-9]{4}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])[T ]([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9]' THEN TIMESTAMPDIFF(SECOND, '1970-01-01 00:00:00', STR_TO_DATE(REPLACE(LEFT(r.send_date, 19), 'T', ' '), '%Y-%m-%d %H:%i:%s')) END, -62135596800)
FROM results r
WHERE r.campaign_id IS NOT NULL AND NOT EXISTS (SELECT 1 FROM ruphish_delivery d WHERE d.result_id = r.id);

-- Removal
-- Participants, events and deliveries are now the only identity, engagement and delivery
-- authorities, so the copies they replace are removed with their indexes. Startup drops
-- each one still present after the data is recorded, so an interrupted removal resumes.
DROP INDEX events_create_key ON events;
DROP INDEX events_recipient_identity ON events;
DROP INDEX events_1 ON events;
ALTER TABLE events DROP COLUMN email, DROP COLUMN recipient_id;
ALTER TABLE results DROP COLUMN status, DROP COLUMN reported, DROP COLUMN send_date, DROP COLUMN modified_date, DROP COLUMN ip, DROP COLUMN latitude, DROP COLUMN longitude;
DROP TABLE ruphish_event_receipts;

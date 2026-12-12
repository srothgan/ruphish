-- Ruphish 0.2.0. Campaign participants separate reporting identity from recipients.
-- MySQL commits each DDL statement implicitly. Startup applies each schema statement
-- only if its object is absent, then runs the data section and records this version in
-- one transaction, so an interrupted upgrade resumes safely.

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

CREATE INDEX ruphish_events_participant ON events (participant_id, id);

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

UPDATE ruphish_participants SET reference = LOWER(HEX(RANDOM_BYTES(16)));

UPDATE events e
JOIN ruphish_participant_recipients l ON l.result_id = e.recipient_id
SET e.participant_id = l.participant_id;

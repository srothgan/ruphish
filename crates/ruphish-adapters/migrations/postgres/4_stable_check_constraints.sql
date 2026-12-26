-- PostgreSQL prints a VARCHAR column's IN list differently after a dump and restore, which the
-- startup schema check rejects. Comparing as text keeps the printed definition identical.

ALTER TABLE ruphish_campaign_policy
  DROP CONSTRAINT ruphish_campaign_policy_reporting_mode_check,
  ADD CONSTRAINT ruphish_campaign_policy_reporting_mode_check CHECK (reporting_mode::text IN ('identified', 'pseudonymous'));

ALTER TABLE ruphish_delivery
  DROP CONSTRAINT ruphish_delivery_state_check,
  ADD CONSTRAINT ruphish_delivery_state_check CHECK (state::text IN ('ready', 'preparing', 'submitting', 'retry', 'accepted', 'failed', 'unknown', 'blocked', 'cancelled'));

ALTER TABLE ruphish_domain_checks
  DROP CONSTRAINT ruphish_domain_checks_outcome_check,
  ADD CONSTRAINT ruphish_domain_checks_outcome_check CHECK (outcome IS NULL OR outcome::text IN ('passed', 'failed', 'timed_out'));

ALTER TABLE ruphish_profile_tests
  DROP CONSTRAINT ruphish_profile_tests_kind_check,
  DROP CONSTRAINT ruphish_profile_tests_outcome_check,
  DROP CONSTRAINT ruphish_profile_tests_check,
  ADD CONSTRAINT ruphish_profile_tests_kind_check CHECK (kind::text IN ('connection', 'email')),
  ADD CONSTRAINT ruphish_profile_tests_outcome_check CHECK (outcome::text IN ('running', 'submitting', 'passed', 'accepted', 'failed', 'interrupted', 'unknown')),
  ADD CONSTRAINT ruphish_profile_tests_check CHECK ((finished_at IS NULL AND outcome::text IN ('running', 'submitting')) OR (finished_at IS NOT NULL AND outcome::text NOT IN ('running', 'submitting')));

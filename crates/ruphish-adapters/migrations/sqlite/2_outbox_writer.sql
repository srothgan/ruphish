-- The provider event writer owns the webhook outbox, as on MySQL and PostgreSQL.
DROP TRIGGER ruphish_event_insert;
DROP TRIGGER ruphish_event_delete;

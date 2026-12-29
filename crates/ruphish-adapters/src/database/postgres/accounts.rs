//! PostgreSQL accounts; see `database::shared::accounts`.
use crate::database::postgres as provider;
crate::database::shared::accounts::repository!();

/// Start or advance the session generation of an account.
const ADVANCE_EPOCH: &str = "INSERT INTO ruphish_auth_state(user_id,epoch) VALUES(?,1) ON CONFLICT(user_id) DO UPDATE SET epoch=ruphish_auth_state.epoch+1";
const SAVE_PREFERENCES: &str = "INSERT INTO ruphish_user_preferences(user_id,language,format_locale,time_zone,show_utc_offset) VALUES(?,?,?,?,?) ON CONFLICT(user_id) DO UPDATE SET language=excluded.language,format_locale=excluded.format_locale,time_zone=excluded.time_zone,show_utc_offset=excluded.show_utc_offset";

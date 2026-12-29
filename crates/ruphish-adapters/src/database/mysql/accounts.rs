//! MySQL accounts; see `database::shared::accounts`.
use crate::database::mysql as provider;
crate::database::shared::accounts::repository!();

/// Start or advance the session generation of an account.
const ADVANCE_EPOCH: &str = "INSERT INTO ruphish_auth_state(user_id,epoch) VALUES(?,1) ON DUPLICATE KEY UPDATE epoch=epoch+1";
const SAVE_PREFERENCES: &str = "INSERT INTO ruphish_user_preferences(user_id,language,format_locale,time_zone,show_utc_offset) VALUES(?,?,?,?,?) ON DUPLICATE KEY UPDATE language=VALUES(language),format_locale=VALUES(format_locale),time_zone=VALUES(time_zone),show_utc_offset=VALUES(show_utc_offset)";

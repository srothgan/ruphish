//! The evidence query of the dashboard; see `database::shared::overview`.
use crate::database::sqlite as provider;
crate::database::shared::overview::repository!();

/// Group by campaign participant in both reporting modes, excluding ambiguous
/// historical addresses exactly as per-campaign analysis does. Shared domain rules derive
/// progression from evidence without changing the recorded history.
///
/// CROSS JOIN and the unary plus fix the plan: read the events of each participant through their
/// own index. SQLite otherwise reads all events of the campaign again for every participant.
fn outcomes() -> String {
    let flags = provider::engagement::FLAGS;
    let message = crate::reporting::event_message();
    format!(
        r#"outcomes AS (
            SELECT min(CASE WHEN e.message='Email Sent' THEN e.observed END) AS first_sent, {flags}
            FROM ruphish_participants p CROSS JOIN (
                SELECT e.campaign_id,e.participant_id,unixepoch(e.time) AS observed,{message} AS message,e.metadata AS details
                FROM events e
            ) e ON e.participant_id=p.id AND +e.campaign_id=p.campaign_id
            WHERE (?3 IS NULL OR p.campaign_id=?3) AND e.observed<=?2
            GROUP BY p.id
            HAVING first_sent IS NOT NULL AND (?1 IS NULL OR first_sent>=?1)
        )"#
    )
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        reason = "Disposable database setup and assertions"
    )]
    use super::*;
    use sqlx::Connection;
    use std::sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    };

    /// Steps of the virtual machine for the posture of one campaign and of all campaigns.
    async fn work(participants: i64) -> u64 {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("overview.db");
        let config = crate::database::Config::Sqlite { path: path.clone() };
        let db = crate::database::open(config, Default::default())
            .await
            .unwrap();
        db.close().await;
        let options = sqlx::sqlite::SqliteConnectOptions::new().filename(&path);
        let mut c = sqlx::SqliteConnection::connect_with(&options)
            .await
            .unwrap();
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "INSERT INTO users(id,username,api_key,role_id,password_change_required,account_locked) VALUES(1,'owner','key',1,FALSE,FALSE);
             INSERT INTO campaigns(id,user_id,name,status) VALUES(1,1,'First','In progress'),(2,1,'Second','In progress');
             WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n WHERE x<{participants}) INSERT INTO ruphish_participants(campaign_id,reference) SELECT 1+x%2,printf('%032x',x) FROM n;
             INSERT INTO events(campaign_id,time,kind,metadata,participant_id,source) SELECT p.campaign_id,'2026-12-20T10:00:00Z',k.value,'',p.id,'public' FROM ruphish_participants p, json_each('[\"email_sent\",\"email_opened\",\"link_clicked\",\"email_opened\"]') k;"
        )))
        .execute(&mut c)
        .await
        .unwrap();
        let steps = Arc::new(AtomicU64::new(0));
        let counter = steps.clone();
        c.lock_handle()
            .await
            .unwrap()
            .set_progress_handler(1, move || {
                counter.fetch_add(1, Ordering::Relaxed);
                true
            });
        for (campaign, expected) in [(Some(1), participants / 2), (None, participants)] {
            let posture = aggregate(&mut c, None, 2_000_000_000, campaign)
                .await
                .unwrap();
            assert_eq!(posture.clicked, expected);
        }
        c.lock_handle().await.unwrap().remove_progress_handler();
        steps.load(Ordering::Relaxed)
    }

    #[tokio::test]
    async fn the_work_grows_with_the_participants_not_their_square() {
        let (small, large) = (work(200).await, work(2000).await);
        assert!(large <= small * 12, "{small} -> {large} steps");
    }
}

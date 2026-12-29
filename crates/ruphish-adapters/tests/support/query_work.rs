//! Physical work over startup-migrated disposable schemas and production statements.
use super::*;
use futures_util::FutureExt;
use sqlx::Row;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[path = "../../src/database/mysql/worker_sql.rs"]
mod mysql_worker;
#[path = "../../src/database/postgres/worker_sql.rs"]
mod postgres_worker;
#[path = "../../src/database/sqlite/worker_sql.rs"]
mod sqlite_worker;

#[path = "../../src/database/mysql/inventory_sql.rs"]
mod mysql_inventory;
#[path = "../../src/database/postgres/inventory_sql.rs"]
mod postgres_inventory;
#[path = "../../src/database/sqlite/inventory_sql.rs"]
mod sqlite_inventory;

// These connections inspect real engines; no query or transaction is mocked.
pub(super) enum Inspector {
    Sqlite(sqlx::SqliteConnection),
    Mysql(sqlx::MySqlConnection),
    Postgres(sqlx::PgConnection),
}

impl Inspector {
    pub(super) async fn execute(&mut self, sql: &str) {
        match self {
            Self::Sqlite(c) => {
                sqlx::raw_sql(sqlx::AssertSqlSafe(sql.to_owned()))
                    .execute(c)
                    .await
                    .unwrap();
            }
            Self::Mysql(c) => {
                sqlx::raw_sql(sqlx::AssertSqlSafe(sql.to_owned()))
                    .execute(c)
                    .await
                    .unwrap();
            }
            Self::Postgres(c) => {
                sqlx::raw_sql(sqlx::AssertSqlSafe(sql.to_owned()))
                    .execute(c)
                    .await
                    .unwrap();
            }
        }
    }

    /// Gives raw-seeded recipients the participants launch would have allocated.
    pub(super) async fn attribute_audience(&mut self) {
        let sql = match self {
            Self::Sqlite(_) => super::seeded_audience::SQLITE,
            Self::Mysql(_) => super::seeded_audience::MYSQL,
            Self::Postgres(_) => super::seeded_audience::POSTGRES,
        };
        self.execute(sql).await;
    }

    pub(super) async fn scalar(&mut self, sql: &str) -> i64 {
        let sql = sqlx::AssertSqlSafe(sql.to_owned());
        match self {
            Self::Sqlite(c) => sqlx::query_scalar(sql).fetch_one(c).await.unwrap(),
            Self::Mysql(c) => sqlx::query_scalar(sql).fetch_one(c).await.unwrap(),
            Self::Postgres(c) => sqlx::query_scalar(sql).fetch_one(c).await.unwrap(),
        }
    }

    pub(super) async fn texts(&mut self, sql: &str) -> Vec<String> {
        let sql = sqlx::AssertSqlSafe(sql.to_owned());
        match self {
            Self::Sqlite(c) => sqlx::query_scalar(sql).fetch_all(c).await.unwrap(),
            Self::Mysql(c) => sqlx::query_scalar(sql).fetch_all(c).await.unwrap(),
            Self::Postgres(c) => sqlx::query_scalar(sql).fetch_all(c).await.unwrap(),
        }
    }

    async fn ids(&mut self, sql: &str) -> Vec<i64> {
        let sql = sqlx::AssertSqlSafe(sql.to_owned());
        match self {
            Self::Sqlite(c) => sqlx::query_scalar(sql).fetch_all(c).await.unwrap(),
            Self::Mysql(c) => sqlx::query_scalar(sql).fetch_all(c).await.unwrap(),
            Self::Postgres(c) => sqlx::query_scalar(sql).fetch_all(c).await.unwrap(),
        }
    }

    async fn totals(&mut self, sql: &str) -> Vec<(i64, i64)> {
        self.counts(sql, "total").await
    }

    async fn counts(&mut self, sql: &str, column: &str) -> Vec<(i64, i64)> {
        let sql = sqlx::AssertSqlSafe(sql.to_owned());
        match self {
            Self::Sqlite(c) => sqlx::query(sql)
                .fetch_all(c)
                .await
                .unwrap()
                .iter()
                .map(|r| (r.get("id"), r.get(column)))
                .collect(),
            Self::Mysql(c) => sqlx::query(sql)
                .fetch_all(c)
                .await
                .unwrap()
                .iter()
                .map(|r| (r.get("id"), r.get(column)))
                .collect(),
            Self::Postgres(c) => sqlx::query(sql)
                .fetch_all(c)
                .await
                .unwrap()
                .iter()
                .map(|r| (r.get("id"), r.get(column)))
                .collect(),
        }
    }

    async fn analyze(&mut self, tables: &[&str]) {
        for table in tables {
            let command = match self {
                Self::Mysql(_) => format!("ANALYZE TABLE {table}"),
                _ => format!("ANALYZE {table}"),
            };
            self.execute(&command).await;
        }
    }

    /// Execute the actual statement, including UPDATEs. The caller rolls back
    /// mutations between samples. Metrics exclude EXPLAIN and fixture setup.
    async fn measure(&mut self, sql: &str, label: &str) -> u64 {
        let (work, plan) = match self {
            Self::Sqlite(c) => {
                let plan = sqlx::query(sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {sql}")))
                    .fetch_all(&mut *c)
                    .await
                    .unwrap()
                    .iter()
                    .map(|r| r.get::<String, _>("detail"))
                    .collect::<Vec<_>>()
                    .join("\n");
                let count = Arc::new(AtomicUsize::new(0));
                let counter = count.clone();
                c.lock_handle()
                    .await
                    .unwrap()
                    .set_progress_handler(1, move || {
                        counter.fetch_add(1, Ordering::Relaxed);
                        true
                    });
                sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
                    .execute(&mut *c)
                    .await
                    .unwrap();
                c.lock_handle().await.unwrap().remove_progress_handler();
                (count.load(Ordering::Relaxed) as u64, plan)
            }
            Self::Mysql(c) => {
                let plan: String =
                    sqlx::query_scalar(sqlx::AssertSqlSafe(format!("EXPLAIN FORMAT=JSON {sql}")))
                        .fetch_one(&mut *c)
                        .await
                        .unwrap();
                let before = mysql_reads(c).await;
                sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
                    .execute(&mut *c)
                    .await
                    .unwrap();
                (mysql_reads(c).await - before, plan)
            }
            Self::Postgres(c) => {
                let lines: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                    "EXPLAIN (ANALYZE, BUFFERS, TIMING OFF) {sql}"
                )))
                .fetch_all(c)
                .await
                .unwrap();
                // The root's shared buffers include descendant execution work;
                // planning buffers appear later and are deliberately excluded.
                let buffers = lines
                    .iter()
                    .take_while(|s| !s.starts_with("Planning:"))
                    .find(|s| s.contains("Buffers: shared"));
                let work = buffers.map_or(0, |line| {
                    line.split_whitespace()
                        .filter_map(|part| {
                            part.strip_prefix("hit=")
                                .or_else(|| part.strip_prefix("read="))
                                .and_then(|n| n.parse::<u64>().ok())
                        })
                        .sum()
                });
                (work, lines.join("\n"))
            }
        };
        println!("{label}: work={work}\n{plan}");
        work
    }

    pub(super) async fn seed_numbers(&mut self, size: i64) {
        self.execute("CREATE TABLE work_numbers(n BIGINT PRIMARY KEY)")
            .await;
        self.execute("INSERT INTO work_numbers VALUES(1)").await;
        let mut current = 1;
        while current < size {
            let next = (current * 2).min(size);
            self.execute(&format!(
                "INSERT INTO work_numbers SELECT n+{current} FROM work_numbers WHERE n<={}",
                next - current
            ))
            .await;
            current = next;
        }
    }
}

async fn mysql_reads(c: &mut sqlx::MySqlConnection) -> u64 {
    sqlx::query("SHOW SESSION STATUS WHERE Variable_name IN ('Handler_read_first','Handler_read_key','Handler_read_last','Handler_read_next','Handler_read_prev','Handler_read_rnd','Handler_read_rnd_next')")
        .fetch_all(c).await.unwrap().iter().map(|r| r.get::<String,_>("Value").parse::<u64>().unwrap()).sum()
}

fn bound(sql: &str, args: &[i64]) -> String {
    let mut sql = sql.to_owned();
    if sql.contains('$') {
        for (i, value) in args.iter().enumerate().rev() {
            sql = sql.replace(&format!("${}", i + 1), &value.to_string());
        }
    } else {
        for value in args {
            sql = sql.replacen('?', &value.to_string(), 1);
        }
    }
    sql
}

async fn recovery(inspect: &mut Inspector) {
    let statements = match inspect {
        Inspector::Sqlite(_) => [
            sqlite_worker::DELIVERY_PREPARING,
            sqlite_worker::DELIVERY_SUBMITTING,
            sqlite_worker::MAILBOX,
            sqlite_worker::WEBHOOK,
        ],
        Inspector::Mysql(_) => [
            mysql_worker::DELIVERY_PREPARING,
            mysql_worker::DELIVERY_SUBMITTING,
            mysql_worker::MAILBOX,
            mysql_worker::WEBHOOK,
        ],
        Inspector::Postgres(_) => [
            postgres_worker::DELIVERY_PREPARING,
            postgres_worker::DELIVERY_SUBMITTING,
            postgres_worker::MAILBOX,
            postgres_worker::WEBHOOK,
        ],
    };
    inspect.seed_numbers(100_000).await;
    inspect.execute("INSERT INTO ruphish_mailboxes(id,owner_id,name,enabled,host,port,username,password,tls,folder,lease) VALUES(10,1,'expired',FALSE,'localhost',993,'u','p',TRUE,'INBOX',900),(11,1,'current',FALSE,'localhost',993,'u','p',TRUE,'INBOX',1100);
        INSERT INTO ruphish_webhook_jobs(id,webhook_id,revision,event_id,state,lease) VALUES(10,1,1,10,'running',900),(11,1,1,11,'running',1100);
        INSERT INTO ruphish_delivery(result_id,campaign_id,state,due,generation,lease_until) VALUES(10,10,'preparing',0,2,900),(11,10,'preparing',0,2,1100),(12,10,'submitting',0,2,900),(13,10,'submitting',0,2,1100);
        INSERT INTO ruphish_delivery_attempt(result_id,generation,started,state,message_id) VALUES(10,2,800,'preparing','a'),(10,1,700,'preparing','stale'),(11,2,800,'preparing','b'),(12,2,800,'submitting','c'),(12,1,700,'submitting','stale'),(13,2,800,'submitting','d');
        INSERT INTO ruphish_mailbox_runs(id,mailbox_id,started) VALUES(10,10,800),(11,11,800);
        INSERT INTO ruphish_webhook_attempts(id,job_id,attempt,started) VALUES(10,10,1,800),(11,11,1,800);").await;
    let mut samples = Vec::new();
    for size in [0, 10_000, 100_000] {
        if size > 0 {
            inspect.execute("DELETE FROM ruphish_delivery_attempt WHERE result_id>100; DELETE FROM ruphish_delivery WHERE result_id>100; DELETE FROM ruphish_mailbox_runs WHERE id>100; DELETE FROM ruphish_webhook_attempts WHERE id>100;").await;
            inspect.execute(&format!("INSERT INTO ruphish_delivery(result_id,campaign_id,state,due) SELECT n+100,20,'accepted',0 FROM work_numbers WHERE n<={size};
                INSERT INTO ruphish_delivery_attempt(result_id,generation,started,finished,state,message_id) SELECT n+100,1,1,2,'accepted','historical' FROM work_numbers WHERE n<={size};
                INSERT INTO ruphish_mailbox_runs(id,mailbox_id,started,finished,code) SELECT n+100,CASE WHEN n%2=0 THEN 10 ELSE 20 END,1,2,'passed' FROM work_numbers WHERE n<={size};
                INSERT INTO ruphish_webhook_attempts(id,job_id,attempt,started,finished,code) SELECT n+100,CASE WHEN n%2=0 THEN 10 ELSE 20 END,1,1,2,'passed' FROM work_numbers WHERE n<={size};")).await;
        }
        inspect
            .analyze(&[
                "ruphish_delivery",
                "ruphish_delivery_attempt",
                "ruphish_mailbox_runs",
                "ruphish_webhook_attempts",
            ])
            .await;
        let mut sample = Vec::new();
        // Both idle recovery and recovery of a real expired item execute actual
        // UPDATEs. Current leases and older generations must remain untouched.
        for now in [500, 1000] {
            inspect.execute("BEGIN").await;
            for (index, statement) in statements.iter().enumerate() {
                let args = if matches!(inspect, Inspector::Sqlite(_)) {
                    vec![now, now]
                } else if index < 2 {
                    vec![now, now, 10]
                } else {
                    vec![now, if now == 500 { 999 } else { 10 }]
                };
                sample.push(
                    inspect
                        .measure(
                            &bound(statement, &args),
                            &format!("recovery {index}, unrelated={size}, now={now}"),
                        )
                        .await,
                );
            }
            assert_eq!(inspect.scalar("SELECT count(*) FROM ruphish_delivery_attempt WHERE state IN ('abandoned','unknown')").await, if now == 1000 { 2 } else { 0 });
            assert_eq!(
                inspect
                    .scalar("SELECT count(*) FROM ruphish_mailbox_runs WHERE code='interrupted'")
                    .await,
                if now == 1000 { 1 } else { 0 }
            );
            assert_eq!(inspect.scalar("SELECT count(*) FROM ruphish_webhook_attempts WHERE code='outcome_unconfirmed'").await, if now == 1000 { 1 } else { 0 });
            assert_eq!(inspect.scalar("SELECT count(*) FROM ruphish_delivery_attempt WHERE result_id IN (10,12) AND generation=1 AND finished IS NULL").await, 2);
            assert_eq!(inspect.scalar("SELECT count(*) FROM ruphish_delivery_attempt WHERE generation=2 AND ((result_id=10 AND state='abandoned' AND finished=1000) OR (result_id=12 AND state='unknown' AND finished=1000))").await, if now == 1000 { 2 } else { 0 });
            assert_eq!(inspect.scalar("SELECT count(*) FROM ruphish_delivery_attempt WHERE result_id IN (11,13) AND finished IS NULL").await, 2);
            assert_eq!(
                inspect
                    .scalar(
                        "SELECT count(*) FROM ruphish_mailbox_runs WHERE id=11 AND finished IS NULL"
                    )
                    .await,
                1
            );
            assert_eq!(inspect.scalar("SELECT count(*) FROM ruphish_webhook_attempts WHERE id=11 AND finished IS NULL").await, 1);
            inspect.execute("ROLLBACK").await;
        }
        println!("Recovery unrelated={size}, measured work={sample:?}");
        samples.push(sample);
    }
    for sample in &samples[1..] {
        for (base, actual) in samples[0].iter().zip(sample) {
            assert!(
                *actual <= base + 200,
                "Completed history increased recovery work: {samples:?}"
            );
        }
    }
}

async fn baseline_indexes(inspect: &mut Inspector, config: impl Fn() -> Config) {
    inspect.execute("INSERT INTO ruphish_mailbox_runs(id,mailbox_id,started,finished,code) VALUES(99,99,1,2,'preserved')").await;
    let provider = match inspect {
        Inspector::Sqlite(_) => "sqlite",
        Inspector::Mysql(_) => "mysql",
        Inspector::Postgres(_) => "postgres",
    };
    for _ in 0..2 {
        let db = database::open(config(), Policy::default()).await.unwrap();
        db.close().await;
        assert_eq!(inspect.scalar("SELECT count(*) FROM ruphish_mailbox_runs WHERE id=99 AND finished=2 AND code='preserved'").await, 1);
    }
    // Missing and altered indexes must be rejected, not silently repaired or
    // accepted under the baseline history. Preserve existing data.
    let drop_index = if provider == "mysql" {
        "DROP INDEX ruphish_mailbox_runs_unfinished ON ruphish_mailbox_runs"
    } else {
        "DROP INDEX ruphish_mailbox_runs_unfinished"
    };
    inspect.execute(drop_index).await;
    let rejected = database::open(config(), Policy::default()).await;
    assert!(match rejected {
        Err(database::Error::Invalid(message)) if provider == "sqlite" =>
            message.contains("versioned schema objects differ from their migrations"),
        Err(database::Error::UnsupportedSchema) if provider != "sqlite" => true,
        _ => false,
    });
    inspect
        .execute("CREATE INDEX ruphish_mailbox_runs_unfinished ON ruphish_mailbox_runs(started)")
        .await;
    let rejected = database::open(config(), Policy::default()).await;
    assert!(match rejected {
        Err(database::Error::Invalid(message)) if provider == "sqlite" =>
            message.contains("versioned schema objects differ from their migrations"),
        Err(database::Error::UnsupportedSchema) if provider != "sqlite" => true,
        _ => false,
    });
    inspect.execute(drop_index).await;
    let migration = match provider {
        "mysql" => include_str!("../../migrations/mysql/1_baseline.sql"),
        "postgres" => include_str!("../../migrations/postgres/1_baseline.sql"),
        _ => include_str!("../../migrations/sqlite/1_baseline.sql"),
    };
    let original = migration
        .lines()
        .find(|line| line.starts_with("CREATE INDEX ruphish_mailbox_runs_unfinished "))
        .unwrap();
    inspect.execute(original).await;
    let db = database::open(config(), Policy::default()).await.unwrap();
    db.close().await;
    assert_eq!(inspect.scalar("SELECT count(*) FROM ruphish_mailbox_runs WHERE id=99 AND finished=2 AND code='preserved'").await,1);
}

#[tokio::test]
async fn sqlite_recovery_query_work() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    let db = database::open(Config::Sqlite { path: path.clone() }, Policy::default())
        .await
        .unwrap();
    db.close().await;
    let connection = sqlx::SqliteConnection::connect_with(
        &sqlx::sqlite::SqliteConnectOptions::new().filename(&path),
    )
    .await
    .unwrap();
    let mut inspect = Inspector::Sqlite(connection);
    baseline_indexes(&mut inspect, || Config::Sqlite { path: path.clone() }).await;
    recovery(&mut inspect).await;
}

#[tokio::test]
#[ignore = "Requires canonical MySQL fixture"]
async fn mysql_recovery_query_work() {
    let (connection, config) = fixture().await;
    let db = database::open(Config::MySql(config.clone()), Policy::default())
        .await
        .unwrap();
    db.close().await;
    let mut inspect = Inspector::Mysql(connection);
    println!("Disposable MySQL database: {}", config.database);
    let outcome = std::panic::AssertUnwindSafe(async {
        baseline_indexes(&mut inspect, || Config::MySql(config.clone())).await;
        recovery(&mut inspect).await;
    })
    .catch_unwind()
    .await;
    inspect
        .execute(&format!("DROP DATABASE `{}`", config.database))
        .await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

#[tokio::test]
#[ignore = "Requires canonical PostgreSQL fixture"]
async fn postgres_recovery_query_work() {
    let (mut admin, config) = postgres_fixture().await;
    let db = database::open(Config::Postgres(config.clone()), Policy::default())
        .await
        .unwrap();
    db.close().await;
    let mut inspect = Inspector::Postgres(postgres_inspect(&config).await);
    println!("Disposable PostgreSQL database: {}", config.database);
    let outcome = std::panic::AssertUnwindSafe(async {
        baseline_indexes(&mut inspect, || Config::Postgres(config.clone())).await;
        recovery(&mut inspect).await;
    })
    .catch_unwind()
    .await;
    drop(inspect);
    postgres_cleanup(&mut admin, &config).await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

#[tokio::test]
async fn sqlite_fairness_query_work() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    let db = database::open(Config::Sqlite { path: path.clone() }, Policy::default())
        .await
        .unwrap();
    db.close().await;
    let connection = sqlx::SqliteConnection::connect_with(
        &sqlx::sqlite::SqliteConnectOptions::new().filename(&path),
    )
    .await
    .unwrap();
    let mut inspect = Inspector::Sqlite(connection);
    fairness(&mut inspect).await;
}

#[tokio::test]
#[ignore = "Requires canonical MySQL fixture"]
async fn mysql_fairness_query_work() {
    let (connection, config) = fixture().await;
    let db = database::open(Config::MySql(config.clone()), Policy::default())
        .await
        .unwrap();
    db.close().await;
    let mut inspect = Inspector::Mysql(connection);
    println!("Disposable MySQL database: {}", config.database);
    let outcome = std::panic::AssertUnwindSafe(fairness(&mut inspect))
        .catch_unwind()
        .await;
    inspect
        .execute(&format!("DROP DATABASE `{}`", config.database))
        .await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

#[tokio::test]
#[ignore = "Requires canonical PostgreSQL fixture"]
async fn postgres_fairness_query_work() {
    let (mut admin, config) = postgres_fixture().await;
    let db = database::open(Config::Postgres(config.clone()), Policy::default())
        .await
        .unwrap();
    db.close().await;
    let mut inspect = Inspector::Postgres(postgres_inspect(&config).await);
    println!("Disposable PostgreSQL database: {}", config.database);
    let outcome = std::panic::AssertUnwindSafe(fairness(&mut inspect))
        .catch_unwind()
        .await;
    drop(inspect);
    postgres_cleanup(&mut admin, &config).await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

/// The statement choosing the next message, or checking a `chosen` one again.
fn choice(
    inspect: &Inspector,
    now: i64,
    (closed, waiting): (&str, &str),
    chosen: Option<i64>,
) -> String {
    let statement = match (inspect, chosen) {
        (Inspector::Sqlite(_), _) => sqlite_worker::CANDIDATE,
        (Inspector::Mysql(_), None) => mysql_worker::CANDIDATE,
        (Inspector::Mysql(_), Some(_)) => mysql_worker::RECHECK,
        (Inspector::Postgres(_), None) => postgres_worker::CANDIDATE,
        (Inspector::Postgres(_), Some(_)) => postgres_worker::RECHECK,
    };
    let list = |ids: &str| match inspect {
        Inspector::Postgres(_) => format!("'{{{ids}}}'"),
        _ => format!("'[{ids}]'"),
    };
    let mut args = vec![now, -998, -997, now, now];
    args.extend(chosen);
    bound(statement, &args)
        .replace("-998", &list(closed))
        .replace("-997", &list(waiting))
}

async fn fairness(inspect: &mut Inspector) {
    let working_hours = match inspect {
        Inspector::Sqlite(_) => sqlite_worker::WORKING_HOURS,
        Inspector::Mysql(_) => mysql_worker::WORKING_HOURS,
        Inspector::Postgres(_) => postgres_worker::WORKING_HOURS,
    };
    inspect.seed_numbers(100_000).await;
    inspect.execute("INSERT INTO campaigns(id,user_id,name,status,smtp_id) VALUES(10,1,'first','In progress',10),(11,1,'second','In progress',11),(12,1,'future','Queued',12),(20,2,'unrelated','Completed',20),(21,1,'busy','In progress',11);
        INSERT INTO smtp(id,user_id,name,modified_date) VALUES(10,1,'first','rev'),(11,1,'second','rev'),(12,1,'future','rev');
        INSERT INTO results(id,campaign_id,user_id,email) VALUES(10,10,1,'first@example.test'),(11,11,1,'second@example.test'),(12,10,1,'accepted1@example.test'),(13,11,1,'accepted2@example.test'),(14,12,1,'future@example.test');
        INSERT INTO ruphish_delivery(result_id,campaign_id,state,due,last_claim) VALUES(10,10,'ready',100,1),(11,11,'retry',100,5),(12,10,'accepted',100,900),(13,11,'accepted',100,500),(14,12,'ready',10000,0);
        INSERT INTO ruphish_domains(id,owner_id,name,origin,hostname,enabled,challenge,challenge_expires,verified_until,checked_at) VALUES(10,1,'first','https://first.example.test','first.example.test',TRUE,'proof',100000,100000,1000),(11,1,'second','https://second.example.test','second.example.test',TRUE,'proof',100000,100000,1000);
        INSERT INTO ruphish_campaign_domains VALUES(10,10),(11,11),(12,10);
        INSERT INTO ruphish_campaign_policy(campaign_id,redirect_url,working_hours) VALUES(10,'','{}'),(11,'',NULL),(12,'','{}'),(20,'','{}');").await;
    inspect.attribute_audience().await;
    let mut samples = Vec::new();
    for size in [0, 10_000, 100_000] {
        if size > 0 {
            inspect.execute("DELETE FROM ruphish_delivery WHERE result_id>100; DELETE FROM results WHERE id>100;").await;
            inspect.execute(&format!("INSERT INTO results(id,campaign_id,user_id,email) SELECT n+100,20,2,'history@example.test' FROM work_numbers WHERE n<={size};
                INSERT INTO ruphish_delivery(result_id,campaign_id,state,due,last_claim) SELECT n+100,20,'accepted',100,9999 FROM work_numbers WHERE n<={size};")).await;
        }
        inspect
            .analyze(&["ruphish_delivery", "campaigns", "results"])
            .await;
        let mut sample = Vec::new();
        // Only campaigns with due work are evaluated, never future or completed ones.
        let sql = bound(working_hours, &[1000]);
        assert_eq!(inspect.ids(&sql).await, [10]);
        sample.push(
            inspect
                .measure(&sql, &format!("working hours, unrelated={size}"))
                .await,
        );
        for case in 0..10 {
            if [7, 8].contains(&case) && matches!(inspect, Inspector::Sqlite(_)) {
                continue;
            }
            inspect.execute("BEGIN").await;
            match case {
                2 => inspect.execute("INSERT INTO ruphish_delivery(result_id,campaign_id,state,due,lease_until) VALUES(15,21,'preparing',100,2000)").await,
                3 => inspect.execute("INSERT INTO ruphish_profile_cooldown(profile_id,until_time,revision,blocked) VALUES(11,2000,'rev',FALSE)").await,
                4 => inspect.execute("UPDATE ruphish_domains SET enabled=FALSE WHERE id=11").await,
                5 => inspect.execute("UPDATE ruphish_delivery SET due=10000 WHERE state IN ('ready','retry')").await,
                _ => (),
            }
            let now = if case == 0 { 0 } else { 1000 };
            // Case 6 holds the campaign that is otherwise next.
            let closed = if case == 6 { "11" } else { "" };
            // Case 9 waits for the sending profile of that campaign.
            let waiting = if case == 9 { "11" } else { "" };
            // The server providers check the chosen message again after locking its campaign.
            let chosen = match case {
                7 => Some(10),
                8 => Some(999),
                _ => None,
            };
            let sql = choice(inspect, now, (closed, waiting), chosen);
            let expected = match case {
                0 | 5 | 8 => vec![],
                1 => vec![11],
                _ => vec![10],
            };
            assert_eq!(
                inspect.ids(&sql).await,
                expected,
                "Fairness case {case}: accepted history must affect priority"
            );
            sample.push(
                inspect
                    .measure(&sql, &format!("fairness case={case}, unrelated={size}"))
                    .await,
            );
            inspect.execute("ROLLBACK").await;
        }
        println!("Fairness unrelated={size}, measured work={sample:?}");
        samples.push(sample);
    }
    for sample in &samples[1..] {
        for (base, actual) in samples[0].iter().zip(sample) {
            assert!(
                *actual <= base + 500,
                "Unrelated completed campaign history increased candidate work: {samples:?}"
            );
        }
    }
    backlog(inspect).await;
    due_completion(inspect).await;
}

/// Several campaigns share a large backlog of due messages. Choosing the next one reads each
/// message at most a few times, however many campaigns there are.
async fn backlog(inspect: &mut Inspector) {
    inspect
        .execute("DELETE FROM ruphish_delivery WHERE result_id>100; DELETE FROM results WHERE id>100;
            INSERT INTO campaigns(id,user_id,name,status,smtp_id) SELECT n+100,1,'waiting','In progress',n+100 FROM work_numbers WHERE n<=50;
            INSERT INTO smtp(id,user_id,name,modified_date) SELECT n+100,1,'waiting','rev' FROM work_numbers WHERE n<=50;
            INSERT INTO ruphish_campaign_domains SELECT n+100,10 FROM work_numbers WHERE n<=50;
            INSERT INTO ruphish_campaign_policy(campaign_id,redirect_url) SELECT n+100,'' FROM work_numbers WHERE n<=50;")
        .await;
    let mut work = Vec::new();
    for (campaigns, messages) in [(5, 3_000), (5, 30_000), (50, 30_000)] {
        inspect.execute("DELETE FROM ruphish_delivery WHERE result_id>1000; DELETE FROM results WHERE id>1000;").await;
        // Message n belongs to campaign 101+n%campaigns; the last one has the earliest due time
        // but was claimed most recently, and the next to last is closed.
        inspect.execute(&format!("INSERT INTO results(id,campaign_id,user_id,email) SELECT n+1000,101+n%{campaigns},1,'waiting@example.test' FROM work_numbers WHERE n<={messages};
            INSERT INTO ruphish_delivery(result_id,campaign_id,state,due,last_claim) SELECT n+1000,101+n%{campaigns},CASE WHEN n%7=0 THEN 'retry' ELSE 'ready' END,CASE WHEN n%{campaigns}>={campaigns}-2 THEN 100 WHEN n={messages}-{campaigns}+2 THEN 200 ELSE 300 END,CASE WHEN n%{campaigns}={campaigns}-1 THEN 50 ELSE 0 END FROM work_numbers WHERE n<={messages};")).await;
        inspect
            .analyze(&["ruphish_delivery", "campaigns", "results"])
            .await;
        let closed = (99 + campaigns).to_string();
        let sql = choice(inspect, 1000, (&closed, ""), None);
        // Unclaimed campaigns come before both claimed ones; the earliest due time decides
        // between them, not the order in which their messages were stored.
        let expected = messages - campaigns + 2 + 1000;
        assert_eq!(inspect.ids(&sql).await, [expected]);
        let chosen = inspect
            .measure(
                &sql,
                &format!("choice, {messages} due in {campaigns} campaigns"),
            )
            .await;
        if !matches!(inspect, Inspector::Sqlite(_)) {
            let sql = choice(inspect, 1000, (&closed, ""), Some(expected));
            assert_eq!(inspect.ids(&sql).await, [expected]);
            let again = inspect
                .measure(&sql, &format!("check again, {messages} due"))
                .await;
            assert!(again <= 200, "a chosen message is found directly: {again}");
        }
        work.push(chosen);
    }
    println!("Backlog work={work:?}");
    let per_message = match inspect {
        Inspector::Sqlite(_) => 40,
        // Handler reads, and shared buffers holding many messages each.
        _ => 4,
    };
    for (messages, work) in [3_000, 30_000, 30_000].into_iter().zip(&work) {
        assert!(*work <= messages * per_message + 5_000, "{work:?}");
    }
}

/// The deadline check runs every second, so campaigns that are not due must cost nothing.
async fn due_completion(inspect: &mut Inspector) {
    let statement = match inspect {
        Inspector::Sqlite(_) => sqlite_worker::DUE_COMPLETION,
        Inspector::Mysql(_) => mysql_worker::DUE_COMPLETION,
        Inspector::Postgres(_) => postgres_worker::DUE_COMPLETION,
    };
    inspect
        .execute("UPDATE campaigns SET complete_by=900 WHERE id=10; UPDATE campaigns SET complete_by=800 WHERE id=11; UPDATE campaigns SET complete_by=700 WHERE id=20;")
        .await;
    let mut work = Vec::new();
    for size in [0, 20_000] {
        if size > 0 {
            inspect
                .execute(&format!("INSERT INTO campaigns(id,user_id,name,status,complete_by) SELECT n+1000,1,'open','In progress',CASE WHEN n<={size}/2 THEN 5000 END FROM work_numbers WHERE n<={size}"))
                .await;
        }
        inspect.analyze(&["campaigns"]).await;
        // The oldest unfinished one; the completed campaign had an earlier deadline.
        assert_eq!(inspect.ids(&bound(statement, &[1000])).await, [11]);
        assert!(inspect.ids(&bound(statement, &[799])).await.is_empty());
        work.push(
            inspect
                .measure(
                    &bound(statement, &[1000]),
                    &format!("due completion, not due={size}"),
                )
                .await,
        );
    }
    assert!(work[1] <= work[0] + 50, "{work:?}");
}

#[path = "../../src/resources/summaries.rs"]
mod summary_sql;

#[tokio::test]
async fn sqlite_summaries_query_work() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    let db = database::open(Config::Sqlite { path: path.clone() }, Policy::default())
        .await
        .unwrap();
    db.close().await;
    let connection = sqlx::SqliteConnection::connect_with(
        &sqlx::sqlite::SqliteConnectOptions::new().filename(&path),
    )
    .await
    .unwrap();
    let mut inspect = Inspector::Sqlite(connection);
    summaries(&mut inspect).await;
}

#[tokio::test]
#[ignore = "Requires canonical MySQL fixture"]
async fn mysql_summaries_query_work() {
    let (connection, config) = fixture().await;
    let db = database::open(Config::MySql(config.clone()), Policy::default())
        .await
        .unwrap();
    db.close().await;
    let mut inspect = Inspector::Mysql(connection);
    println!("Disposable MySQL database: {}", config.database);
    let outcome = std::panic::AssertUnwindSafe(summaries(&mut inspect))
        .catch_unwind()
        .await;
    inspect
        .execute(&format!("DROP DATABASE `{}`", config.database))
        .await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

#[tokio::test]
#[ignore = "Requires canonical PostgreSQL fixture"]
async fn postgres_summaries_query_work() {
    let (mut admin, config) = postgres_fixture().await;
    let db = database::open(Config::Postgres(config.clone()), Policy::default())
        .await
        .unwrap();
    db.close().await;
    let mut inspect = Inspector::Postgres(postgres_inspect(&config).await);
    println!("Disposable PostgreSQL database: {}", config.database);
    let outcome = std::panic::AssertUnwindSafe(summaries(&mut inspect))
        .catch_unwind()
        .await;
    drop(inspect);
    postgres_cleanup(&mut admin, &config).await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

async fn summaries(inspect: &mut Inspector) {
    inspect.seed_numbers(100_000).await;
    let seed = if matches!(inspect, Inspector::Mysql(_)) {
        resource_summaries::SEED.replace("INSERT INTO groups", "INSERT INTO `groups`")
    } else {
        resource_summaries::SEED.to_owned()
    };
    inspect.execute(&seed).await;
    let mut samples = Vec::new();
    for size in [0, 10_000, 100_000] {
        if size > 0 {
            inspect.execute("DELETE FROM ruphish_campaign_policy WHERE campaign_id>100; DELETE FROM campaigns WHERE id>100; DELETE FROM group_targets WHERE target_id>100; DELETE FROM targets WHERE id>100;").await;
            inspect.execute(&format!("INSERT INTO campaigns(id,user_id,name,status,template_id,page_id,smtp_id) SELECT n+100,2,'Unrelated',CASE WHEN n%2=0 THEN 'Completed' ELSE 'In progress' END,20,20,20 FROM work_numbers WHERE n<={size};
                INSERT INTO ruphish_campaign_policy(campaign_id,redirect_url,learning_page_id) SELECT n+100,'',20 FROM work_numbers WHERE n<={size};
                INSERT INTO targets(id,email) SELECT n+100,'unrelated@example.test' FROM work_numbers WHERE n<={size};
                INSERT INTO group_targets(group_id,target_id) SELECT 20,n+100 FROM work_numbers WHERE n<={size};")).await;
        }
        inspect
            .analyze(&["campaigns", "ruphish_campaign_policy", "group_targets"])
            .await;
        let mut sample = Vec::new();
        for kind in [
            Kind::Group,
            Kind::Template,
            Kind::Page,
            Kind::Profile,
            Kind::LearningPage,
        ] {
            let table = match kind {
                Kind::Group if matches!(inspect, Inspector::Mysql(_)) => "`groups`",
                Kind::Group => "groups",
                Kind::Template => "templates",
                Kind::Page => "pages",
                Kind::Profile => "smtp",
                Kind::LearningPage => "ruphish_learning_pages",
            };
            let dialect = match inspect {
                Inspector::Sqlite(_) => summary_sql::Dialect::Sqlite,
                Inspector::Mysql(_) => summary_sql::Dialect::Mysql,
                Inspector::Postgres(_) => summary_sql::Dialect::Postgres,
            };
            let statement = summary_sql::query(kind, table, dialect);
            // Detail cost stays bounded by the selected resource, across creators.
            for id in [Some(10), Some(11), Some(999)] {
                let value = id.unwrap_or(-999);
                let sql = bound(&statement, &[value, value]).replace("-999", "NULL");
                let expected = match (kind, id) {
                    (Kind::Group, Some(10)) => vec![(10, 0)],
                    (Kind::Group, Some(11)) => vec![(11, 2)],
                    (_, Some(10)) => vec![(10, 4)],
                    (_, Some(11)) => vec![(11, 0)],
                    _ => vec![],
                };
                assert_eq!(inspect.totals(&sql).await, expected, "{kind:?}, id={id:?}");
                sample.push(
                    inspect
                        .measure(
                            &sql,
                            &format!("summary {kind:?}, id={id:?}, unrelated={size}"),
                        )
                        .await,
                );
            }
        }
        println!("Summaries unrelated={size}, measured work={sample:?}");
        samples.push(sample);
    }
    for sample in &samples[1..] {
        for (base, actual) in samples[0].iter().zip(sample) {
            assert!(
                *actual <= base + 500,
                "Unrelated references increased summary work: {samples:?}"
            );
        }
    }
}

#[tokio::test]
async fn sqlite_mailbox_history_query_work() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    let db = database::open(Config::Sqlite { path: path.clone() }, Policy::default())
        .await
        .unwrap();
    db.close().await;
    let connection = sqlx::SqliteConnection::connect_with(
        &sqlx::sqlite::SqliteConnectOptions::new().filename(&path),
    )
    .await
    .unwrap();
    let mut inspect = Inspector::Sqlite(connection);
    mailbox_history(&mut inspect).await;
}

#[tokio::test]
#[ignore = "Requires canonical MySQL fixture"]
async fn mysql_mailbox_history_query_work() {
    let (connection, config) = fixture().await;
    let db = database::open(Config::MySql(config.clone()), Policy::default())
        .await
        .unwrap();
    db.close().await;
    let mut inspect = Inspector::Mysql(connection);
    println!("Disposable MySQL database: {}", config.database);
    let outcome = std::panic::AssertUnwindSafe(mailbox_history(&mut inspect))
        .catch_unwind()
        .await;
    inspect
        .execute(&format!("DROP DATABASE `{}`", config.database))
        .await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

#[tokio::test]
#[ignore = "Requires canonical PostgreSQL fixture"]
async fn postgres_mailbox_history_query_work() {
    let (mut admin, config) = postgres_fixture().await;
    let db = database::open(Config::Postgres(config.clone()), Policy::default())
        .await
        .unwrap();
    db.close().await;
    let mut inspect = Inspector::Postgres(postgres_inspect(&config).await);
    println!("Disposable PostgreSQL database: {}", config.database);
    let outcome = std::panic::AssertUnwindSafe(mailbox_history(&mut inspect))
        .catch_unwind()
        .await;
    drop(inspect);
    postgres_cleanup(&mut admin, &config).await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

async fn mailbox_history(inspect: &mut Inspector) {
    let statement = match inspect {
        Inspector::Sqlite(_) => sqlite_worker::MAILBOX_HISTORY,
        Inspector::Mysql(_) => mysql_worker::MAILBOX_HISTORY,
        Inspector::Postgres(_) => postgres_worker::MAILBOX_HISTORY,
    };
    inspect.seed_numbers(100_000).await;
    inspect.execute("INSERT INTO ruphish_mailbox_runs(id,mailbox_id,started,finished) SELECT n,10,n,n+1 FROM work_numbers WHERE n<=5;
        INSERT INTO ruphish_mailbox_runs(id,mailbox_id,started,finished) SELECT n+29,11,n,n+1 FROM work_numbers WHERE n<=40;").await;
    let mut samples = Vec::new();
    for size in [0, 10_000, 100_000] {
        if size > 0 {
            inspect
                .execute("DELETE FROM ruphish_mailbox_runs WHERE mailbox_id=20")
                .await;
            inspect.execute(&format!("INSERT INTO ruphish_mailbox_runs(id,mailbox_id,started,finished) SELECT n+2000000,20,n,n+1 FROM work_numbers WHERE n<={size}")).await;
        }
        inspect.analyze(&["ruphish_mailbox_runs"]).await;
        let mut sample = Vec::new();
        for id in [12, 10, 11] {
            let sql = bound(statement, &[id]);
            let expected = match id {
                10 => (1..=5).rev().collect::<Vec<_>>(),
                11 => (40..=69).rev().collect(),
                _ => vec![],
            };
            assert_eq!(inspect.ids(&sql).await, expected);
            sample.push(
                inspect
                    .measure(&sql, &format!("mailbox history id={id}, unrelated={size}"))
                    .await,
            );
        }
        println!("Mailbox history unrelated={size}, measured work={sample:?}");
        samples.push(sample);
    }
    // An index that only filters mailbox_id can still sort all of that mailbox's
    // history. Verify newest-30 remains a bounded lookup as its own history grows.
    let sql = bound(statement, &[11]);
    let own_baseline = inspect.measure(&sql, "mailbox history own=40").await;
    inspect.execute("INSERT INTO ruphish_mailbox_runs(id,mailbox_id,started,finished) SELECT n+1000000,11,n,n+1 FROM work_numbers").await;
    inspect.analyze(&["ruphish_mailbox_runs"]).await;
    assert_eq!(
        inspect.ids(&sql).await,
        (1_099_971..=1_100_000).rev().collect::<Vec<_>>()
    );
    let own_work = inspect.measure(&sql, "mailbox history own=100040").await;
    for sample in &samples[1..] {
        for (base, actual) in samples[0].iter().zip(sample) {
            assert!(
                *actual <= base + 300,
                "Unrelated mailbox history increased work: {samples:?}"
            );
        }
    }
    assert!(
        own_work <= own_baseline + 300,
        "Newest-30 lookup scanned own history: {own_baseline} -> {own_work}"
    );
}

#[tokio::test]
async fn sqlite_inventory_query_work() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    let db = database::open(Config::Sqlite { path: path.clone() }, Policy::default())
        .await
        .unwrap();
    db.close().await;
    let connection = sqlx::SqliteConnection::connect_with(
        &sqlx::sqlite::SqliteConnectOptions::new().filename(&path),
    )
    .await
    .unwrap();
    let mut inspect = Inspector::Sqlite(connection);
    inventory(&mut inspect).await;
}

#[tokio::test]
#[ignore = "Requires canonical MySQL fixture"]
async fn mysql_inventory_query_work() {
    let (connection, config) = fixture().await;
    let db = database::open(Config::MySql(config.clone()), Policy::default())
        .await
        .unwrap();
    db.close().await;
    let mut inspect = Inspector::Mysql(connection);
    println!("Disposable MySQL database: {}", config.database);
    let outcome = std::panic::AssertUnwindSafe(inventory(&mut inspect))
        .catch_unwind()
        .await;
    inspect
        .execute(&format!("DROP DATABASE `{}`", config.database))
        .await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

#[tokio::test]
#[ignore = "Requires canonical PostgreSQL fixture"]
async fn postgres_inventory_query_work() {
    let (mut admin, config) = postgres_fixture().await;
    let db = database::open(Config::Postgres(config.clone()), Policy::default())
        .await
        .unwrap();
    db.close().await;
    let mut inspect = Inspector::Postgres(postgres_inspect(&config).await);
    println!("Disposable PostgreSQL database: {}", config.database);
    let outcome = std::panic::AssertUnwindSafe(inventory(&mut inspect))
        .catch_unwind()
        .await;
    drop(inspect);
    postgres_cleanup(&mut admin, &config).await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}

async fn inventory(inspect: &mut Inspector) {
    let (statements, domains) = match inspect {
        Inspector::Sqlite(_) => (
            [
                sqlite_inventory::TEMPLATES,
                sqlite_inventory::PAGES,
                sqlite_inventory::GROUPS,
                sqlite_inventory::PROFILES,
            ],
            sqlite_inventory::DOMAINS,
        ),
        Inspector::Mysql(_) => (
            [
                mysql_inventory::TEMPLATES,
                mysql_inventory::PAGES,
                mysql_inventory::GROUPS,
                mysql_inventory::PROFILES,
            ],
            mysql_inventory::DOMAINS,
        ),
        Inspector::Postgres(_) => (
            [
                postgres_inventory::TEMPLATES,
                postgres_inventory::PAGES,
                postgres_inventory::GROUPS,
                postgres_inventory::PROFILES,
            ],
            postgres_inventory::DOMAINS,
        ),
    };
    inspect.seed_numbers(100_000).await;
    let seed = if matches!(inspect, Inspector::Mysql(_)) {
        resource_summaries::SEED.replace("INSERT INTO groups", "INSERT INTO `groups`")
    } else {
        resource_summaries::SEED.to_owned()
    };
    inspect.execute(&seed).await;
    inspect.execute("INSERT INTO ruphish_domains(id,owner_id,name,origin,hostname,enabled,challenge,challenge_expires,verified_until,checked_at) VALUES(10,1,'used','https://used.example.test','used.example.test',TRUE,'proof',100000,100000,1000),(11,1,'empty','https://empty.example.test','empty.example.test',TRUE,'proof',100000,100000,1000),(20,2,'other','https://other.example.test','other.example.test',TRUE,'proof',100000,100000,1000);
        INSERT INTO ruphish_campaign_domains(campaign_id,domain_id) VALUES(1,10),(2,10),(5,10),(999,10);").await;
    let mut samples = Vec::new();
    for size in [0, 10_000, 100_000] {
        let groups = if matches!(inspect, Inspector::Mysql(_)) {
            "`groups`"
        } else {
            "groups"
        };
        if size > 0 {
            for table in ["templates", "pages", groups, "smtp"] {
                inspect.execute(&format!("DELETE FROM {table} WHERE id>100; INSERT INTO {table}(id,user_id,name,modified_date) SELECT n+100,2,'unrelated','2026-01-01T00:00:00Z' FROM work_numbers WHERE n<={size}")).await;
            }
            inspect.execute("DELETE FROM ruphish_campaign_domains WHERE campaign_id>1000; DELETE FROM campaigns WHERE id>1000").await;
            inspect.execute(&format!("INSERT INTO campaigns(id,user_id,name,status) SELECT n+1000,2,'Unrelated','Completed' FROM work_numbers WHERE n<={size}; INSERT INTO ruphish_campaign_domains(campaign_id,domain_id) SELECT n+1000,20 FROM work_numbers WHERE n<={size}")).await;
        }
        inspect
            .analyze(&[
                "templates",
                "pages",
                groups,
                "smtp",
                "ruphish_domains",
                "ruphish_campaign_domains",
                "campaigns",
            ])
            .await;
        let mut sample = Vec::new();
        // Shared inventory intentionally counts the entire installation.
        for statement in statements {
            assert_eq!(inspect.scalar(statement).await, 3 + size);
        }
        for id in [10, 11, 999] {
            let sql = format!("{domains} WHERE d.id={id} ORDER BY d.id");
            let expected = match id {
                10 => vec![(10, 3)],
                11 => vec![(11, 0)],
                _ => vec![],
            };
            assert_eq!(inspect.counts(&sql, "campaigns").await, expected);
            sample.push(
                inspect
                    .measure(&sql, &format!("domain id={id:?}, unrelated={size}"))
                    .await,
            );
        }
        println!("Inventory/domain unrelated={size}, measured work={sample:?}");
        samples.push(sample);
    }
    for sample in &samples[1..] {
        for (base, actual) in samples[0].iter().zip(sample) {
            assert!(
                *actual <= base + 500,
                "Unrelated inventory/domain data increased work: {samples:?}"
            );
        }
    }
}

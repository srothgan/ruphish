//! Reports over many participants with several events each, against independently derived
//! expectations, and the work their real statements cause as the audience grows.
use super::query_work::Inspector;
use super::seeded_audience::result;
use super::*;
use futures_util::FutureExt;
use ruphish_domain::events::Kind as EventKind;
use ruphish_domain::reporting::{RecipientSort, SortDirection, Source};
use std::sync::{Arc, Mutex};

const OWNER: auth::Identity = auth::Identity { id: 1, epoch: 0 };
/// The same audience and events, shown by address and by pseudonym.
const CAMPAIGNS: [i64; 2] = [10, 11];
/// Audience row `n` of a campaign has the ID `campaign * ROWS + n`.
const ROWS: i64 = 1_000_000;

async fn seed(inspect: &mut Inspector, participants: i64) {
    inspect.seed_numbers(participants).await;
    inspect.execute("INSERT INTO users(id,username,api_key,role_id,password_change_required,account_locked) VALUES(1,'report-owner','report-key',1,FALSE,FALSE);
        INSERT INTO ruphish_auth_state VALUES(1,0);
        INSERT INTO campaigns(id,user_id,name,status,created_date) VALUES(10,1,'Identified','In progress','2026-12-01T00:00:00Z'),(11,1,'Pseudonymous','In progress','2026-12-01T00:00:00Z');
        INSERT INTO ruphish_campaign_policy(campaign_id,redirect_url,reporting_mode) VALUES(10,'','identified'),(11,'','pseudonymous');").await;
}
/// Adds participants `from..=to` to both campaigns: everyone accepted one message, every second
/// opened it twice, every third clicked, every fifth submitted and every seventh reported it.
async fn grow(inspect: &mut Inspector, from: i64, to: i64) {
    let address = match inspect {
        Inspector::Mysql(_) => "CONCAT('p',n,'@example.test')",
        _ => "'p'||n||'@example.test'",
    };
    for campaign in CAMPAIGNS {
        let base = campaign * ROWS;
        inspect.execute(&format!("INSERT INTO results(id,campaign_id,user_id,email) SELECT {base}+n,{campaign},1,{address} FROM work_numbers WHERE n BETWEEN {from} AND {to}")).await;
        inspect.attribute_audience().await;
        for (kind, hour, every, details, source) in [
            ("email_sent", "10", 1, "", "application"),
            ("email_opened", "11", 2, "", "public"),
            ("email_opened", "12", 2, "", "public"),
            ("link_clicked", "13", 3, "", "public"),
            (
                "form_submitted",
                "14",
                5,
                r#"{"password_present":true}"#,
                "public",
            ),
            ("email_reported", "15", 7, "", "mailbox"),
        ] {
            inspect.execute(&format!("INSERT INTO events(campaign_id,time,kind,metadata,participant_id,source) SELECT {campaign},'2026-12-20T{hour}:00:00Z','{kind}','{details}',l.participant_id,'{source}' FROM work_numbers w JOIN ruphish_participant_recipients l ON l.result_id={base}+w.n WHERE w.n BETWEEN {from} AND {to} AND w.n%{every}=0")).await;
        }
    }
}
/// Accepted, opened, clicked, submitted and reported events of participant `n`.
fn counts(n: i64) -> [i64; 5] {
    let every = |step, count| if n % step == 0 { count } else { 0 };
    [1, every(2, 2), every(3, 1), every(5, 1), every(7, 1)]
}
fn page() -> reporting::Filter {
    reporting::Filter {
        limit: 50,
        ..Default::default()
    }
}

/// Totals, order, pages, filters and exports of 120 participants in both reporting modes.
async fn content(db: &Database, inspect: &mut Inspector) {
    const PARTICIPANTS: i64 = 120;
    seed(inspect, PARTICIPANTS).await;
    grow(inspect, 1, PARTICIPANTS).await;
    let reports = db.reporting();
    for campaign in CAMPAIGNS {
        let number = |shown: &reporting::ParticipantView| result(shown) - campaign * ROWS;
        // Pseudonyms follow stored participants; addresses are ordered as text.
        let mut order: Vec<(i64, String)> = inspect
            .texts(&format!(
                "SELECT reference FROM ruphish_participants WHERE campaign_id={campaign} ORDER BY id"
            ))
            .await
            .iter()
            .enumerate()
            .map(|(index, reference)| {
                let n = i64::from_str_radix(reference, 16).unwrap() - campaign * ROWS;
                let label = if campaign == CAMPAIGNS[0] {
                    format!("p{n}@example.test")
                } else {
                    format!("participant-{}@pseudonymous.invalid", index + 1)
                };
                (n, label)
            })
            .collect();
        if campaign == CAMPAIGNS[0] {
            order.sort_by(|a, b| a.1.cmp(&b.1));
        }
        let labels: std::collections::HashMap<i64, String> = order.iter().cloned().collect();
        let sum = |of: &dyn Fn(i64) -> i64| (1..=PARTICIPANTS).map(of).sum::<i64>();

        let report = reports.analysis(OWNER, campaign, page()).await.unwrap();
        for kind in 0..5 {
            assert_eq!(report.totals[kind], sum(&|n| counts(n)[kind]));
            assert_eq!(report.unique[kind], sum(&|n| counts(n)[kind].min(1)));
        }
        assert_eq!(report.recipient_total, PARTICIPANTS);
        assert_eq!(report.event_total, sum(&|n| counts(n).iter().sum()));

        // Most opens first, equal ones in label order, continued across pages.
        order.sort_by_key(|(n, _)| -counts(*n)[1]);
        let mut shown = Vec::new();
        for offset in [0, 50, 100] {
            let filter = reporting::Filter {
                sort: RecipientSort::Opened,
                order: SortDirection::Desc,
                offset,
                ..page()
            };
            let report = reports.analysis(OWNER, campaign, filter).await.unwrap();
            for row in report.participants {
                assert_eq!(row.counts, counts(number(&row.participant)));
                shown.push((number(&row.participant), row.participant.label));
            }
        }
        assert_eq!(shown, order);

        // The newest events are the reports, latest record first, each with its own person.
        let mut reported: Vec<i64> = Vec::new();
        for event in &report.events[..(PARTICIPANTS / 7) as usize] {
            let shown = event.participant.as_ref().unwrap();
            assert_eq!(event.kind.label(), EventKind::EmailReported.label());
            assert_eq!(shown.label, labels[&number(shown)]);
            reported.push(number(shown));
        }
        reported.sort_unstable();
        let expected: Vec<i64> = (1..=PARTICIPANTS).filter(|n| n % 7 == 0).collect();
        assert_eq!(reported, expected);

        // An event filter keeps the complete history of the participants it selects.
        let clicked = reporting::Filter {
            event: vec![EventKind::LinkClicked],
            ..page()
        };
        let clicked = reports.analysis(OWNER, campaign, clicked).await.unwrap();
        assert_eq!(clicked.recipient_total, PARTICIPANTS / 3);
        assert_eq!(
            clicked.event_total,
            sum(&|n| if n % 3 == 0 {
                counts(n).iter().sum()
            } else {
                0
            })
        );
        let mailbox = reporting::Filter {
            source: Some(Source::Mailbox),
            ..page()
        };
        let mailbox = reports.analysis(OWNER, campaign, mailbox).await.unwrap();
        assert_eq!(mailbox.recipient_total, PARTICIPANTS / 7);
        assert_eq!(mailbox.totals, [0, 0, 0, 0, PARTICIPANTS / 7]);

        let download = reports
            .export(OWNER, campaign, page(), "csv", "events")
            .await
            .unwrap();
        let mut rows = 0;
        for row in csv::Reader::from_reader(download.bytes.as_slice()).records() {
            let row = row.unwrap();
            let n = i64::from_str_radix(&row[2], 16).unwrap() - campaign * ROWS;
            assert_eq!(row[1], labels[&n]);
            rows += 1;
        }
        assert_eq!(rows, report.event_total);
    }
}

/// Work of the report and dashboard statements a server ran for one application database.
enum Meter {
    /// Rows examined, from the server's statistics of the application's prepared statements.
    Mysql,
    /// Rows that every plan node returned or removed, from the plans the server reports.
    Postgres(Arc<Mutex<Vec<String>>>),
}
impl Meter {
    async fn of(&self, inspect: &mut Inspector, reads: impl Future<Output = ()>) -> f64 {
        const EXAMINED: &str = "SELECT CAST(COALESCE(SUM(p.SUM_ROWS_EXAMINED),0) AS SIGNED) FROM performance_schema.prepared_statements_instances p JOIN performance_schema.threads t ON t.THREAD_ID=p.OWNER_THREAD_ID WHERE t.PROCESSLIST_DB=DATABASE() AND p.SQL_TEXT REGEXP '^[[:space:]]*WITH parameters'";
        let before = match self {
            Self::Mysql => inspect.scalar(EXAMINED).await,
            Self::Postgres(plans) => {
                plans.lock().unwrap().clear();
                0
            }
        };
        reads.await;
        match self {
            Self::Mysql => (inspect.scalar(EXAMINED).await - before) as f64,
            Self::Postgres(plans) => plans.lock().unwrap().iter().map(|plan| rows(plan)).sum(),
        }
    }
}
/// Rows returned and removed by every node of an analyzed text plan, over all its loops.
fn rows(plan: &str) -> f64 {
    let value = |line: &str, name: &str| -> Option<f64> {
        let rest = line.split_once(name)?.1;
        let end = rest.find(|c: char| !c.is_ascii_digit() && c != '.');
        rest[..end.unwrap_or(rest.len())].parse().ok()
    };
    let (mut total, mut loops) = (0.0, 1.0);
    for line in plan.lines() {
        if let Some((_, actual)) = line.split_once("(actual ") {
            loops = value(actual, "loops=").unwrap();
            total += value(actual, "rows=").unwrap() * loops;
        } else if line.trim_start().starts_with("Rows Removed by") {
            total += value(line, "Filter: ").unwrap() * loops;
        }
    }
    total
}

/// Ten times the participants cost about ten times the work, even while the server still plans
/// with the statistics of an empty installation.
async fn growth(db: &Database, inspect: &mut Inspector, meter: &Meter) {
    const TABLES: [&str; 5] = [
        "results",
        "events",
        "ruphish_delivery",
        "ruphish_participants",
        "ruphish_participant_recipients",
    ];
    let frozen = if matches!(meter, Meter::Mysql) {
        "STATS_AUTO_RECALC=0"
    } else {
        "SET (autovacuum_enabled=false)"
    };
    for table in TABLES {
        inspect
            .execute(&format!("ALTER TABLE {table} {frozen}"))
            .await;
    }
    seed(inspect, 6000).await;
    for table in TABLES {
        let analyze = if matches!(meter, Meter::Mysql) {
            format!("ANALYZE TABLE {table}")
        } else {
            format!("ANALYZE {table}")
        };
        inspect.execute(&analyze).await;
    }
    let filters = [
        page(),
        reporting::Filter {
            event: vec![EventKind::LinkClicked],
            ..page()
        },
        reporting::Filter {
            source: Some(Source::Public),
            ..page()
        },
    ];
    let mut samples = Vec::new();
    for (from, to) in [(1, 600), (601, 6000)] {
        grow(inspect, from, to).await;
        let mut sample = Vec::new();
        for filter in &filters {
            let report = async {
                for campaign in CAMPAIGNS {
                    let reports = db.reporting();
                    let analysis = reports.analysis(OWNER, campaign, filter.clone());
                    analysis.await.unwrap();
                }
            };
            sample.push(meter.of(inspect, report).await);
        }
        let dashboard = async {
            let now = ruphish_application::datetime::now().as_second();
            let recent = db.overview().snapshot(OWNER, now).await.unwrap().recent;
            assert!(recent.iter().all(|c| c.outcomes.delivered == to));
            let window = ruphish_application::overview::Window::All;
            let posture = db.overview().posture(OWNER, window, now).await.unwrap();
            assert_eq!(posture.counts.delivered, 2 * to);
        };
        sample.push(meter.of(inspect, dashboard).await);
        println!("{to} participants: {sample:?}");
        samples.push(sample);
    }
    for (small, large) in samples[0].iter().zip(&samples[1]) {
        assert!(*small > 1000.0, "the report statements were measured");
        assert!(
            *large <= small * 15.0,
            "ten times the participants examined {small} -> {large} rows"
        );
    }
}

#[tokio::test]
async fn sqlite_reports_of_many_participants() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("reports.db");
    let db = database::open(Config::Sqlite { path: path.clone() }, Policy::default())
        .await
        .unwrap();
    let connection = sqlx::SqliteConnection::connect_with(
        &sqlx::sqlite::SqliteConnectOptions::new().filename(&path),
    )
    .await
    .unwrap();
    content(&db, &mut Inspector::Sqlite(connection)).await;
    db.close().await;
}

async fn mysql(growing: bool) {
    let (connection, config) = fixture().await;
    let db = database::open(Config::MySql(config.clone()), Policy::default())
        .await
        .unwrap();
    let mut inspect = Inspector::Mysql(connection);
    let outcome = std::panic::AssertUnwindSafe(async {
        if growing {
            growth(&db, &mut inspect, &Meter::Mysql).await;
        } else {
            content(&db, &mut inspect).await;
        }
    })
    .catch_unwind()
    .await;
    db.close().await;
    inspect
        .execute(&format!("DROP DATABASE `{}`", config.database))
        .await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}
#[tokio::test]
#[ignore = "Requires canonical MySQL fixture"]
async fn mysql_reports_of_many_participants() {
    mysql(false).await;
}
#[tokio::test]
#[ignore = "Requires canonical MySQL fixture"]
async fn mysql_report_work_grows_with_the_audience_not_its_square() {
    mysql(true).await;
}

/// Collects the plans PostgreSQL sends to the connection that ran each statement.
#[derive(Clone, Default)]
struct Plans(Arc<Mutex<Vec<String>>>);
impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Plans {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        struct Message<'a>(&'a mut Vec<String>);
        impl tracing::field::Visit for Message<'_> {
            fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                if field.name() == "message" && value.contains("WITH parameters AS") {
                    self.0.push(value.to_owned());
                }
            }
            fn record_debug(&mut self, _: &tracing::field::Field, _: &dyn std::fmt::Debug) {}
        }
        if event.metadata().target() == "sqlx::postgres::notice" {
            event.record(&mut Message(&mut self.0.lock().unwrap()));
        }
    }
}
async fn postgres(growing: bool) {
    use tracing_subscriber::layer::SubscriberExt;
    let (mut admin, config) = postgres_fixture().await;
    let plans = Plans::default();
    // The runtime and its connections stay on this thread, as the subscriber does. While there is
    // only one subscriber, tracing asks the thread that first reaches a statement whether anyone
    // listens, which another test's thread would deny. A second one makes it ask all of them.
    let _subscribers = growing.then(|| {
        (
            tracing::Dispatch::new(tracing_subscriber::registry()),
            tracing::subscriber::set_default(tracing_subscriber::registry().with(plans.clone())),
        )
    });
    if growing {
        for (name, value) in [
            ("session_preload_libraries", "auto_explain"),
            ("auto_explain.log_min_duration", "0"),
            ("auto_explain.log_analyze", "on"),
            ("auto_explain.log_timing", "off"),
            ("auto_explain.log_level", "notice"),
        ] {
            sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
                "ALTER DATABASE {} SET {name}='{value}'",
                config.database
            )))
            .execute(&mut admin)
            .await
            .unwrap();
        }
    }
    let db = database::open(Config::Postgres(config.clone()), Policy::default())
        .await
        .unwrap();
    let mut inspect = Inspector::Postgres(postgres_inspect(&config).await);
    let outcome = std::panic::AssertUnwindSafe(async {
        if growing {
            growth(&db, &mut inspect, &Meter::Postgres(plans.0.clone())).await;
        } else {
            content(&db, &mut inspect).await;
        }
    })
    .catch_unwind()
    .await;
    drop(inspect);
    db.close().await;
    postgres_cleanup(&mut admin, &config).await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}
#[tokio::test]
#[ignore = "Requires canonical PostgreSQL fixture"]
async fn postgres_reports_of_many_participants() {
    postgres(false).await;
}
#[tokio::test]
#[ignore = "Requires canonical PostgreSQL fixture"]
async fn postgres_report_work_grows_with_the_audience_not_its_square() {
    postgres(true).await;
}

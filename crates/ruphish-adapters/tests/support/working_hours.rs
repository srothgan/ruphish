//! Reviewed working hours survive drafts and launch unchanged on every provider.
use super::*;
use ruphish_application::campaign::drafts::Configuration;
use ruphish_domain::campaign::draft::{Policy as DraftPolicy, Reference, Selections};
use ruphish_domain::campaign::working_hours::{Day, Definition};

pub(super) async fn exercise(
    db: &Database,
    inspect: &mut Inspector,
    actor: auth::Identity,
    mut input: campaign::Create,
    now: i64,
) {
    let store = db.campaigns();
    input.idempotency = None;
    input.schedule.launch = Some(now + 3600);
    input.policy.redirect_url = Some(String::new());
    let unrestricted = store.create(actor, input.clone(), now).await.unwrap();
    assert!(unrestricted.working_hours.is_none());
    let header = store.header(actor, unrestricted.id).await.unwrap();
    assert!(header.working_hours.is_none());

    let reference = |selection: &campaign::Selection| Reference { id: selection.id };
    let entered = Definition {
        weekdays: vec![Day::Friday, Day::Monday, Day::Friday],
        opens: "22:00".into(),
        closes: "06:00".into(),
        time_zone: "america/new_york".into(),
    };
    let unfinished = Definition {
        closes: String::new(),
        ..entered.clone()
    };
    // Saving needs no finished policy, but launching does.
    let mut configuration = Configuration {
        name: input.name.clone(),
        url: input.url.clone(),
        selection: Selections {
            groups: input.groups.iter().map(reference).collect(),
            template: reference(&input.template),
            page: reference(&input.page),
            smtp: reference(&input.profile),
        },
        policy: Some(DraftPolicy {
            track_opens: input.policy.track_opens,
            redirect_url: input.policy.redirect_url.clone(),
            learning_page_id: None,
        }),
        working_hours: Some(unfinished),
        ..Default::default()
    };
    input.schedule.launch = None;
    let draft = store
        .create_draft(
            actor,
            ("working-hours-draft-01".into(), "unfinished-hours".into()),
            configuration.clone(),
            2,
            now,
        )
        .await
        .unwrap();
    assert_eq!(
        store.draft(actor, draft.id).await.unwrap().configuration,
        configuration
    );
    let refused = store
        .launch_draft(actor, draft.id, draft.revision, input.clone(), now)
        .await;
    assert!(
        matches!(refused, Err(Error::Validation(report)) if report.issues()[0].field == "working_hours.closes")
    );

    configuration.working_hours = Some(entered.clone());
    let saved = store
        .save_draft(
            actor,
            draft.id,
            Some(draft.revision),
            configuration.clone(),
            3,
            now,
        )
        .await
        .unwrap();
    assert_eq!(saved.configuration.working_hours, Some(entered.clone()));
    let mut stale = configuration.clone();
    stale.working_hours = None;
    assert!(matches!(
        store
            .save_draft(actor, draft.id, Some(draft.revision), stale, 3, now)
            .await,
        Err(Error::Changed)
    ));
    // Neither dropping nor changing the saved hours is the launch that was reviewed.
    let mut changed = entered.clone();
    changed.weekdays = vec![Day::Friday];
    for unreviewed in [None, Some(changed.policy().unwrap())] {
        let mut input = input.clone();
        input.schedule.working_hours = unreviewed;
        assert!(matches!(
            store
                .launch_draft(actor, draft.id, saved.revision, input, now)
                .await,
            Err(Error::Changed)
        ));
    }
    let restricted = input.clone();
    input.schedule.working_hours = Some(entered.policy().unwrap());
    let launched = store
        .launch_draft(actor, draft.id, saved.revision, input, now)
        .await
        .unwrap();
    let canonical = Definition {
        weekdays: vec![Day::Monday, Day::Friday],
        opens: "22:00".into(),
        closes: "06:00".into(),
        time_zone: "America/New_York".into(),
    };
    let shown = |hours: &Option<campaign::working_hours::WorkingHours>| {
        hours.as_ref().map(Definition::from)
    };
    assert_eq!(shown(&launched.working_hours), Some(canonical.clone()));
    let header = store.header(actor, launched.id).await.unwrap();
    assert_eq!(shown(&header.working_hours), Some(canonical));

    // Damaged hours must not read as an unrestricted campaign.
    let id = launched.id;
    inspect
        .execute(&format!(
            "UPDATE ruphish_campaign_policy SET working_hours='{{}}' WHERE campaign_id={id}"
        ))
        .await;
    assert!(store.header(actor, id).await.is_err());
    assert!(store.get(actor, id).await.is_err());
    for id in [unrestricted.id, launched.id] {
        store.delete(actor, id).await.unwrap();
    }
    enforce(&*store, inspect, actor, restricted, now).await;
}

/// Every day from `opens`, for `minutes`, in UTC.
fn daily(opens: i64, minutes: i64) -> Option<campaign::working_hours::WorkingHours> {
    let time = |instant: i64| {
        let minute = instant.div_euclid(60).rem_euclid(24 * 60);
        format!("{:02}:{:02}", minute / 60, minute % 60)
    };
    let hours = Definition {
        weekdays: vec![
            Day::Monday,
            Day::Tuesday,
            Day::Wednesday,
            Day::Thursday,
            Day::Friday,
            Day::Saturday,
            Day::Sunday,
        ],
        opens: time(opens),
        closes: time(opens + minutes * 60),
        time_zone: "UTC".into(),
    };
    Some(hours.policy().unwrap())
}

/// Hours hold claims and submissions without spending retries or stopping other campaigns.
async fn enforce(
    store: &dyn campaign::Store,
    inspect: &mut Inspector,
    actor: auth::Identity,
    mut input: campaign::Create,
    now: i64,
) {
    input.schedule.launch = None;
    let opens = (now.div_euclid(60) + 10) * 60;
    let closes = opens + 5 * 60;
    input.schedule.working_hours = daily(opens, 5);
    let restricted = store.create(actor, input.clone(), now).await.unwrap();
    // The restricted campaign is due first and shares its profile with this one.
    input.schedule.working_hours = None;
    let open = store.create(actor, input.clone(), now + 1).await.unwrap();
    let other = store.claim(now + 1, &[]).await.unwrap().unwrap();
    assert_eq!(
        other.campaign_id, open.id,
        "a closed campaign blocks nobody"
    );
    assert!(store.arm(&other, now + 1).await.unwrap());
    store.finish(&other, Ok(()), now + 1).await.unwrap();
    assert!(store.claim(opens - 1, &[]).await.unwrap().is_none());

    // A temporary failure while open: the retry comes due inside the window.
    let first = store.claim(opens, &[]).await.unwrap().unwrap();
    assert_eq!(first.campaign_id, restricted.id);
    assert!(store.arm(&first, opens).await.unwrap());
    let temporary = campaign::DeliveryFailure::new(
        campaign::FailureKind::Retryable,
        campaign::Stage::Envelope,
        Some(451),
    );
    store.finish(&first, Err(temporary), opens).await.unwrap();
    let delivery = async || {
        let view = store.deliveries(actor, restricted.id, 0, 10).await.unwrap();
        view.items.into_iter().next().unwrap()
    };
    let due = delivery().await.due;
    assert!((opens..closes).contains(&due));

    // Hours close between the claim and the submission.
    let late = store.claim(closes - 1, &[]).await.unwrap().unwrap();
    assert!(!store.arm(&late, closes).await.unwrap());
    assert!(store.release(&late, closes).await.unwrap());
    assert!(store.claim(closes, &[]).await.unwrap().is_none());
    let waiting = delivery().await;
    assert_eq!(
        (waiting.state.as_str(), waiting.due, waiting.retries),
        ("ready", due, 1)
    );
    let attempts: Vec<_> = waiting.attempts.iter().map(|a| a.state.as_str()).collect();
    assert_eq!(attempts, ["cancelled", "retry"]);

    // An operator's retry of a rejected recipient does not bypass the hours either. The domain is
    // checked again so that only the hours decide on the following day.
    let tomorrow = opens + 24 * 60 * 60;
    inspect
        .execute(&format!(
            "UPDATE ruphish_domains SET checked_at={0}; UPDATE ruphish_delivery SET state='failed' WHERE campaign_id={1}",
            closes,
            restricted.id
        ))
        .await;
    let failed = delivery().await;
    store
        .resolve(
            actor,
            restricted.id,
            failed.participant.reference.as_ref().unwrap(),
            failed.generation,
            "retry",
            closes + 1,
        )
        .await
        .unwrap();
    assert!(store.claim(closes + 1, &[]).await.unwrap().is_none());
    assert!(store.claim(tomorrow - 1, &[]).await.unwrap().is_none());
    let next = store.claim(tomorrow, &[]).await.unwrap().unwrap();
    assert_eq!(next.campaign_id, restricted.id);

    // Damage found after the claim holds the message, and only this campaign.
    inspect
        .execute(&format!(
            "UPDATE ruphish_campaign_policy SET working_hours='{{}}' WHERE campaign_id={}",
            restricted.id
        ))
        .await;
    assert!(!store.arm(&next, tomorrow).await.unwrap());
    assert!(store.release(&next, tomorrow).await.unwrap());
    let healthy = store.create(actor, input, tomorrow).await.unwrap();
    let claim = store.claim(tomorrow, &[]).await.unwrap().unwrap();
    assert_eq!(claim.campaign_id, healthy.id);
    store
        .complete(actor, restricted.id, tomorrow)
        .await
        .unwrap();
    let pending = format!(
        "SELECT count(*) FROM ruphish_delivery WHERE campaign_id={} AND state<>'cancelled'",
        restricted.id
    );
    assert_eq!(inspect.scalar(&pending).await, 0);
    for id in [restricted.id, open.id, healthy.id] {
        store.delete(actor, id).await.unwrap();
    }
}

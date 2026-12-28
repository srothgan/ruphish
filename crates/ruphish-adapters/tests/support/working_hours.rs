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
    input.launch = Some(now + 3600);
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
    input.launch = None;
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
        input.working_hours = unreviewed;
        assert!(matches!(
            store
                .launch_draft(actor, draft.id, saved.revision, input, now)
                .await,
            Err(Error::Changed)
        ));
    }
    input.working_hours = Some(entered.policy().unwrap());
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
}

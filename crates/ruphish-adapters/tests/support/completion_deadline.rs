//! Completion deadlines keep one confirmed value under competing operators on every provider.
use super::*;

pub(super) async fn exercise(
    db: &Database,
    actor: auth::Identity,
    mut input: campaign::Create,
    now: i64,
) {
    let store = db.campaigns();
    input.idempotency = None;
    let launch = now + 3600;
    input.schedule.launch = Some(launch);
    let open_ended = store.create(actor, input.clone(), now).await.unwrap();
    assert_eq!((open_ended.complete_by, open_ended.revision), (None, 1));
    // Beyond 2038, where a 32-bit column would fail.
    let distant = 4_102_444_800;
    input.schedule.complete_by = Some(distant);
    let id = store.create(actor, input.clone(), now).await.unwrap().id;
    let stored = async |id| {
        let header = store.header(actor, id).await.unwrap();
        let campaign = store.get(actor, id).await.unwrap();
        assert_eq!(
            (header.complete_by, header.revision),
            (campaign.complete_by, campaign.revision)
        );
        (header.complete_by, header.revision)
    };
    assert_eq!(stored(id).await, (Some(distant), 1));

    // Two operators act on the same confirmed state: one change is saved and one is refused.
    let (first, second) = tokio::join!(
        store.set_completion_deadline(actor, id, Some(1), Some(launch + 60), now),
        store.set_completion_deadline(actor, id, Some(1), Some(launch + 120), now),
    );
    let saved = match (first, second) {
        (Ok(saved), Err(Error::Changed)) => {
            assert_eq!(saved.record.complete_by, Some(launch + 60));
            saved.record
        }
        (Err(Error::Changed), Ok(saved)) => {
            assert_eq!(saved.record.complete_by, Some(launch + 120));
            saved.record
        }
        (first, second) => panic!("{:?} and {:?}", first.err(), second.err()),
    };
    assert_eq!(stored(id).await, (saved.complete_by, 2));
    assert_eq!(stored(open_ended.id).await, (None, 1), "another campaign");

    // A refused deadline changes neither the value nor the revision.
    assert!(matches!(
        store
            .set_completion_deadline(actor, id, Some(2), Some(launch), now)
            .await,
        Err(Error::Validation(_))
    ));
    assert_eq!(stored(id).await, (saved.complete_by, 2));
    store
        .set_completion_deadline(actor, id, Some(2), None, now)
        .await
        .unwrap();
    assert_eq!(stored(id).await, (None, 3));

    // Completion and an edit compete: whichever is first, the campaign ends completed and keeps
    // the deadline only if that edit was confirmed.
    let (completed, edited) = tokio::join!(
        store.complete(actor, id, now),
        store.set_completion_deadline(actor, id, Some(3), Some(distant), now),
    );
    completed.unwrap();
    let kept = match edited {
        Ok(_) => (Some(distant), 4),
        Err(Error::CampaignCompleted) => (None, 3),
        Err(error) => panic!("{error:?}"),
    };
    assert_eq!(stored(id).await, kept);
    assert_eq!(
        store.header(actor, id).await.unwrap().status,
        campaign::CampaignStatus::Completed
    );
    for deadline in [None, Some(distant)] {
        assert!(matches!(
            store
                .set_completion_deadline(actor, id, Some(kept.1), deadline, now)
                .await,
            Err(Error::CampaignCompleted)
        ));
    }
    assert_eq!(stored(id).await, kept);
    for id in [id, open_ended.id] {
        store.delete(actor, id).await.unwrap();
    }
    assert!(matches!(
        store
            .set_completion_deadline(actor, id, Some(kept.1), None, now)
            .await,
        Err(Error::NotFound(_))
    ));
    due(&*store, actor, input.clone(), now).await;
    delivery(&*store, actor, input, now).await;
}

/// Servers sharing a database complete each due campaign once, by its current deadline only.
async fn due(
    store: &dyn campaign::Store,
    actor: auth::Identity,
    mut input: campaign::Create,
    now: i64,
) {
    let deadline = now + 7200;
    let mut ids = Vec::new();
    // Created latest first, so the order of completion cannot come from the identity.
    for complete_by in [Some(deadline + 2), Some(deadline + 1), Some(deadline), None] {
        input.schedule.complete_by = complete_by;
        ids.push(store.create(actor, input.clone(), now).await.unwrap().id);
    }
    let [latest, middle, first, open] = ids[..] else {
        unreachable!()
    };
    let completed = async |id| store.get(actor, id).await.unwrap().completed;
    let unfinished = completed(first).await;
    assert_eq!(store.complete_due(deadline - 1).await.unwrap(), None);
    assert_eq!(completed(first).await, unfinished);
    assert_eq!(store.complete_due(deadline).await.unwrap(), Some(first));
    let at_deadline = completed(first).await;
    assert_ne!(at_deadline, unfinished);
    assert_eq!(store.complete_due(deadline).await.unwrap(), None);

    // An operator was first: the deadline neither repeats the completion nor changes its time.
    store.complete(actor, middle, deadline).await.unwrap();
    // Several servers were down for a day and start together.
    let late = deadline + 86_400;
    let (a, b, c) = tokio::join!(
        store.complete_due(late),
        store.complete_due(late),
        store.complete_due(late),
    );
    let done: Vec<_> = [a, b, c].into_iter().filter_map(Result::unwrap).collect();
    assert_eq!(done, [latest], "completed once, by one server");
    assert_eq!(completed(middle).await, at_deadline);
    assert!(
        completed(latest).await > at_deadline,
        "the real completion time, not the deadline"
    );
    // Completion is not an operator's edit of the plan.
    let header = store.header(actor, latest).await.unwrap();
    assert_eq!(
        (header.complete_by, header.revision),
        (Some(deadline + 2), 1)
    );
    assert_eq!(completed(open).await, unfinished);
    for id in ids {
        store.delete(actor, id).await.unwrap();
    }

    // An operator moves the deadline at the moment it is applied: exactly one of both happens.
    input.schedule.complete_by = Some(deadline);
    for _ in 0..8 {
        let id = store.create(actor, input.clone(), now).await.unwrap().id;
        let moved = Some(late + 60);
        let (applied, edited) = tokio::join!(
            store.complete_due(deadline),
            store.set_completion_deadline(actor, id, Some(1), moved, deadline),
        );
        let applied = applied.unwrap();
        let header = store.header(actor, id).await.unwrap();
        let finished = header.status == campaign::CampaignStatus::Completed;
        match edited {
            Ok(_) => {
                assert_eq!((applied, finished), (None, false));
                assert_eq!(header.complete_by, moved);
                assert_eq!(store.complete_due(late).await.unwrap(), None);
            }
            Err(Error::CampaignCompleted) => {
                assert_eq!((applied, finished), (Some(id), true));
                assert_eq!(header.complete_by, Some(deadline));
            }
            Err(error) => panic!("{error:?}"),
        }
        store.delete(actor, id).await.unwrap();
    }
}

/// A deadline stops an email that is still being prepared, and lets a submitted one settle.
async fn delivery(
    store: &dyn campaign::Store,
    actor: auth::Identity,
    mut input: campaign::Create,
    now: i64,
) {
    input.schedule.launch = None;
    input.schedule.complete_by = Some(now + 60);
    for submitted in [false, true] {
        let id = store.create(actor, input.clone(), now).await.unwrap().id;
        let claim = store.claim(now, &[]).await.unwrap().unwrap();
        assert_eq!(claim.campaign_id, id);
        if submitted {
            assert!(store.arm(&claim, now).await.unwrap());
        }
        assert_eq!(store.complete_due(now + 60).await.unwrap(), Some(id));
        assert!(!store.arm(&claim, now + 60).await.unwrap());
        store.finish(&claim, Ok(()), now + 61).await.unwrap();
        let view = store.deliveries(actor, id, 0, 10).await.unwrap();
        let states: Vec<_> = view.items.iter().map(|item| item.state.as_str()).collect();
        assert_eq!(states, [if submitted { "accepted" } else { "cancelled" }]);
        assert_eq!(
            store.header(actor, id).await.unwrap().status,
            campaign::CampaignStatus::Completed
        );
        assert!(store.claim(now + 62, &[]).await.unwrap().is_none());
        store.delete(actor, id).await.unwrap();
    }
}

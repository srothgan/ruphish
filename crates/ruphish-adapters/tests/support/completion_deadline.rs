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
    let id = store.create(actor, input, now).await.unwrap().id;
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
}

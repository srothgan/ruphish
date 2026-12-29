//! Campaigns that share a sending profile take turns, however quickly it sends.
use super::*;

pub(super) async fn exercise(
    db: &Database,
    actor: auth::Identity,
    mut input: campaign::Create,
    now: i64,
) {
    let recipients = (0..4)
        .map(|index| Recipient {
            email: format!("turn-{index}@example.test"),
            ..Recipient::default()
        })
        .collect();
    let group = db
        .resources()
        .save(
            actor,
            resource("Fair turns", Content::Group(recipients)),
            None,
            None,
        )
        .await
        .unwrap();
    input.groups = vec![campaign::Selection {
        id: group.id,
        revision: None,
    }];
    input.idempotency = None;
    let campaigns = db.campaigns();
    let mut created = Vec::new();
    for _ in 0..2 {
        created.push(
            campaigns
                .create(actor, input.clone(), now)
                .await
                .unwrap()
                .id,
        );
    }
    // Every message is claimed and accepted within the same second.
    let mut turns = Vec::new();
    for _ in 0..8 {
        let claim = campaigns.claim(now, &[]).await.unwrap().unwrap();
        assert_eq!(claim.profile_id, input.profile.id);
        assert!(campaigns.arm(&claim, now).await.unwrap());
        campaigns.finish(&claim, Ok(()), now).await.unwrap();
        turns.push(claim.campaign_id);
        // A profile that has to wait is passed over without losing its turn.
        assert!(
            campaigns
                .claim(now, &[claim.profile_id])
                .await
                .unwrap()
                .is_none()
        );
    }
    assert_eq!(turns, created.repeat(4), "campaigns alternate");
    for id in created {
        campaigns.delete(actor, id).await.unwrap();
    }
}

//! Groups whose members need several inserts keep their order, their shared members and, when a
//! write fails, everything they contained before.
use super::launch_batches::{accept, reject};
use super::query_work::Inspector;
use super::*;

/// More than two full batches of rows.
const MEMBERS: usize = 2500;

fn members(first_name: &str) -> Vec<Recipient> {
    (0..MEMBERS)
        .map(|index| Recipient {
            // Neither the order of the addresses nor their number tells the order of the group.
            email: format!("m{}@example.test", (index * 7919) % MEMBERS),
            first_name: format!("{first_name} {index}"),
            last_name: "Example".into(),
            position: "Analyst".into(),
        })
        .collect()
}
fn group(name: &str, members: &[Recipient]) -> Input {
    resource(name, Content::Group(members.to_vec()))
}

pub(super) async fn exercise(db: &Database, inspect: &mut Inspector, actor: auth::Identity) {
    let resources = db.resources();
    let targets = "SELECT count(*) FROM targets";
    let memberships = "SELECT count(*) FROM group_targets";
    let before = (
        inspect.scalar(targets).await,
        inspect.scalar(memberships).await,
    );
    let all = members("First");
    let large = resources
        .save(actor, group("Large group", &all), None, None)
        .await
        .unwrap();
    let other = resources
        .save(actor, group("Second large group", &all), None, None)
        .await
        .unwrap();
    let stored = async |id| {
        let group = resources.get(actor, Kind::Group, id).await.unwrap();
        let Content::Group(members) = group.content else {
            panic!("a group contains members")
        };
        members
    };
    assert_eq!(stored(large.id).await, all, "members keep their order");
    // Imported data can contain a person in two groups, and associations without a person or group.
    inspect.execute(&format!("INSERT INTO group_targets(group_id,target_id) SELECT {},id FROM targets WHERE id IN (SELECT target_id FROM group_targets WHERE group_id={}) AND first_name IN ('First 3','First 4'); INSERT INTO group_targets(group_id,target_id) VALUES({},NULL),(NULL,NULL)", other.id, large.id, other.id)).await;
    let shared = stored(other.id).await.len();
    assert_eq!(shared, MEMBERS + 2);

    let mut changed = members("Second");
    changed.pop();
    let last = &changed.last().unwrap().email;
    let revision = Some(large.revision.to_string());
    reject(inspect, "targets", last).await;
    let failed = resources
        .save(
            actor,
            group("Large group", &changed),
            Some(large.id),
            revision.clone(),
        )
        .await;
    assert!(failed.is_err());
    accept(inspect, "targets").await;
    assert_eq!(stored(large.id).await, all, "a failed edit changes nothing");

    let edited = resources
        .save(
            actor,
            group("Large group", &changed),
            Some(large.id),
            revision.clone(),
        )
        .await
        .unwrap();
    assert_eq!(stored(large.id).await, changed);
    assert_eq!(
        stored(other.id).await.len(),
        shared,
        "the other group keeps shared members"
    );
    assert!(matches!(
        resources
            .save(actor, group("Large group", &all), Some(large.id), revision)
            .await,
        Err(Error::Changed)
    ));
    assert_eq!(
        inspect.scalar(targets).await - before.0,
        (MEMBERS - 1 + MEMBERS + 2) as i64,
        "nobody remains outside of a group"
    );
    for (id, revision) in [(large.id, edited.revision), (other.id, other.revision)] {
        resources
            .delete(actor, Kind::Group, id, Some(revision.to_string()))
            .await
            .unwrap();
    }
    inspect
        .execute("DELETE FROM group_targets WHERE group_id IS NULL")
        .await;
    assert_eq!(
        (
            inspect.scalar(targets).await,
            inspect.scalar(memberships).await
        ),
        before
    );
}

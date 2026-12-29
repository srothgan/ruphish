//! Atomic campaign persistence; launches, reads, completion and removal.

macro_rules! repository {
    () => {
        use crate::database::events::NewEvent;
        use provider::dialect;
        use provider::events;
        use ruphish_domain::{events::Kind as EventKind, reporting::Mode as ReportingMode};

        mod idempotency {
            use super::provider::dialect;
            crate::campaigns::idempotency::repository!(dialect::Connection, dialect::POSTGRES);
        }
        mod audience {
            use super::provider::dialect;
            crate::campaigns::audience::repository!(dialect::Connection, dialect::POSTGRES);
        }
        mod deliveries {
            use super::provider::dialect;
            crate::campaigns::deliveries::repository!(dialect::Connection, dialect::NAME);
        }
        use crate::campaigns::working_hours;
        use ruphish_application::campaign::idempotency::Operation;

        use ruphish_application::datetime;
        use ruphish_application::{
            auth::{Identity, Permission},
            campaign::*,
            resources::{Content, Error, Kind, Recipient, Resource},
        };
        use sqlx::Row;

        /// Campaign adapter shares the startup-owned database pool.
        #[derive(Clone)]
        pub struct Campaigns {
            pub(super) pool: dialect::Pool,
            content_work: ruphish_application::content_work::ContentWork,
        }
        impl Campaigns {
            /// Use the existing startup/migration lifetime.
            pub fn new(
                pool: dialect::Pool,
                content_work: ruphish_application::content_work::ContentWork,
            ) -> Self {
                Self { pool, content_work }
            }
        }
        fn storage(error: sqlx::Error) -> Error {
            provider::resource_error(error)
        }
        fn text(row: &dialect::Row, key: &str) -> Result<String, Error> {
            Ok(row
                .try_get::<Option<String>, _>(key)
                .map_err(storage)?
                .unwrap_or_default())
        }
        fn stamp(seconds: i64) -> Result<String, Error> {
            datetime::utc_seconds(seconds)
                .map_err(|_| Error::Invalid("Invalid campaign date".into()))
        }
        const ZERO: &str = "0001-01-01T00:00:00Z";
        fn random() -> Result<String, Error> {
            let mut bytes = [0; 16];
            getrandom::fill(&mut bytes).map_err(|_| Error::Internal)?;
            Ok(hex::encode(bytes))
        }
        async fn selection(
            c: &mut dialect::Connection,
            kind: Kind,
            s: &Selection,
        ) -> Result<Resource, Error> {
            let resource = provider::resources::load(c, kind, s.id).await?;
            if s.revision
                .as_ref()
                .is_some_and(|v| v != &resource.revision.to_string())
            {
                return Err(Error::Changed);
            }
            Ok(resource)
        }
        async fn prepare_authorized(
            work: &ruphish_application::content_work::ContentWork,
            c: &mut dialect::Connection,
            input: &Create,
            now: i64,
            lock_domain: bool,
        ) -> Result<Prepared, Error> {
            dialect::bounded_name(&input.name)?;
            let launch = ruphish_application::campaign::preparation::validate(input, now)?;
            let mut groups = Vec::new();
            let mut audience =
                ruphish_application::campaign::preparation::AudienceBuilder::default();
            for s in &input.groups {
                groups.push(audience.add_group(selection(c, Kind::Group, s).await?)?);
            }
            let ruphish_application::campaign::preparation::Audience {
                recipients,
                conflicts,
                conflict_count,
            } = audience.finish()?;
            let template = selection(c, Kind::Template, &input.template).await?;
            let page = selection(c, Kind::Page, &input.page).await?;
            let profile = selection(c, Kind::Profile, &input.profile).await?;
            if !provider::profile_diagnostics::eligible(c, profile.id).await? {
                return Err(Error::ProfileTestRequired);
            }
            let policy = ruphish_application::campaign::preparation::policy(input, &page)?;
            let learning = if let Some(id) = policy.learning_page_id {
                Some(
                    selection(
                        c,
                        Kind::LearningPage,
                        &Selection {
                            id,
                            revision: input.learning_revision.clone(),
                        },
                    )
                    .await?,
                )
            } else {
                None
            };
            // Validate syntax using the same renderer; recipient-dependent failures are still
            // checked before every individual submission.
            let source = input.url.clone();
            let url = work
                .run(move || crate::campaigns::preparation::url(&source))
                .await?;
            let domain_id = provider::domains::eligible(c, &url, now, lock_domain).await?;
            let (page, policy) =
                crate::campaigns::preparation::validate_content(work, page, policy, url).await?;
            Ok(Prepared {
                learning,
                domain_id,
                conflicts,
                conflict_count,
                groups,
                template,
                page,
                profile,
                recipients,
                policy,
                launch,
            })
        }
        pub(super) async fn snapshot(
            c: &mut dialect::Connection,
            id: i64,
        ) -> Result<crate::campaigns::snapshot::Snapshot, Error> {
            let value: Option<String> = sqlx::query_scalar(dialect::sql(
                "SELECT frozen_content FROM campaigns WHERE id=?",
            ))
            .bind(id)
            .fetch_one(&mut *c)
            .await
            .map_err(storage)?;
            crate::campaigns::snapshot::Snapshot::decode(value.as_deref().ok_or(Error::Internal)?)
        }
        async fn load(c: &mut dialect::Connection, id: i64) -> Result<Campaign, Error> {
            load_aggregate(c, id, true).await
        }
        async fn load_aggregate(
            c: &mut dialect::Connection,
            id: i64,
            include_groups: bool,
        ) -> Result<Campaign, Error> {
            let row = sqlx::query(dialect::sql("SELECT * FROM campaigns WHERE id=? "))
                .bind(id)
                .fetch_optional(&mut *c)
                .await
                .map_err(storage)?
                .ok_or(Error::NotFound("Campaign"))?;
            let frozen = snapshot(c, id).await?;
            let resources = vec![frozen.template(), frozen.page(), frozen.sender()];
            let policy = sqlx::query(dialect::sql(
                "SELECT * FROM ruphish_campaign_policy WHERE campaign_id=?",
            ))
            .bind(id)
            .fetch_optional(&mut *c)
            .await
            .map_err(storage)?
            .map(|p| {
                let policy = InteractionPolicy {
                    track_opens: p.try_get("track_opens").map_err(storage)?,
                    redirect_url: text(&p, "redirect_url")?,
                    learning_page_id: p.try_get("learning_page_id").map_err(storage)?,
                };
                let mode = ReportingMode::from_stored(&text(&p, "reporting_mode")?)
                    .ok_or(Error::Internal)?;
                let hours = working_hours::decode(p.try_get("working_hours").map_err(storage)?)?;
                Ok::<_, Error>((policy, mode, hours))
            })
            .transpose()?;
            // Campaigns without recorded policy predate reporting modes and are identified.
            let (policy, reporting, working_hours) = policy.map_or(
                (None, ReportingMode::Identified, None),
                |(policy, mode, hours)| (Some(policy), mode, hours),
            );
            let participants = audience::participants(c, id, reporting).await?;
            let events = audience::events(c, id, reporting, &participants).await?;
            let mut groups = Vec::new();
            // Group membership is recipient identity.
            if include_groups && reporting == ReportingMode::Identified {
                let group_ids: Vec<i64> = sqlx::query_scalar(dialect::sql("SELECT group_id FROM ruphish_campaign_groups WHERE campaign_id=? ORDER BY ordinal"))
                .bind(id)
                .fetch_all(&mut *c)
                .await
                .map_err(storage)?;
                for group_id in group_ids {
                    match provider::resources::load(c, Kind::Group, group_id).await {
                        Ok(r) => groups.push(r),
                        Err(Error::NotFound(_)) => {}
                        Err(e) => return Err(e),
                    }
                }
            }
            Ok(Campaign {
                attribution: provider::attribution::read_at(
                    &row,
                    "user_id",
                    Some(text(&row, "created_date")?),
                )?,
                groups,
                id,
                name: text(&row, "name")?,
                status: CampaignStatus::from_stored(&text(&row, "status")?)
                    .ok_or(Error::Internal)?,
                created: text(&row, "created_date")?,
                launch: text(&row, "launch_date")?,
                send_by: text(&row, "send_by_date")?,
                complete_by: row.try_get("complete_by").map_err(storage)?,
                revision: row.try_get("revision").map_err(storage)?,
                completed: text(&row, "completed_date")?,
                url: text(&row, "url")?,
                resources,
                reporting,
                participants,
                events,
                working_hours,
                policy,
            })
        }
        async fn header(c: &mut dialect::Connection, id: i64) -> Result<CampaignHeader, Error> {
            let frozen = |path| dialect::json_text("c.frozen_content", path);
            let template_name = frozen("template.name");
            let subject = frozen("template.content.subject");
            let envelope_sender = frozen("template.content.envelope_sender");
            let profile_name = frozen("sender.name");
            let from_address = frozen("sender.content.from_address");
            let page_name = frozen("page.name");
            let row=sqlx::query(dialect::sql(format!("SELECT c.created_date,c.user_id,c.edited_by,c.edited_at,c.id,c.name,c.status,c.launch_date,c.send_by_date,c.complete_by,c.completed_date,c.revision,c.url,c.template_id,c.page_id,c.smtp_id,{template_name} AS template_name,{subject} AS subject,{envelope_sender} AS envelope_sender,{profile_name} AS profile_name,{from_address} AS from_address,{page_name} AS page_name,(SELECT count(*) FROM results r WHERE r.campaign_id=c.id) AS total,p.campaign_id AS policy_id,p.redirect_url,p.learning_page_id,p.track_opens,p.reporting_mode,p.working_hours FROM campaigns c LEFT JOIN ruphish_campaign_policy p ON p.campaign_id=c.id WHERE c.id=? "))).bind(id).fetch_optional(&mut *c).await.map_err(storage)?.ok_or(Error::NotFound("Campaign"))?;
            let policy_id: Option<i64> = row.try_get("policy_id").map_err(storage)?;
            let domain: Option<(i64,bool,i64)> = sqlx::query_as(dialect::sql("SELECT d.id,d.enabled,(SELECT eligible_until FROM ruphish_domain_policy WHERE id=d.id) FROM ruphish_campaign_domains cd JOIN ruphish_domains d ON d.id=cd.domain_id  WHERE cd.campaign_id=?")).bind(id).fetch_optional(&mut *c).await.map_err(storage)?;
            let domain_id = domain.map(|d| d.0);
            let domain_block = domain
                .map_or(Err("domain_not_verified"), |(_, enabled, until)| {
                    ruphish_domain::domains::eligibility(
                        enabled,
                        until,
                        ruphish_application::datetime::now().as_second(),
                    )
                })
                .err()
                .map(str::to_owned);
            Ok(CampaignHeader {
                attribution: provider::attribution::read_at(
                    &row,
                    "user_id",
                    Some(text(&row, "created_date")?),
                )?,
                domain_id,
                domain_block,
                id,
                name: text(&row, "name")?,
                reporting: crate::reporting::mode(row.try_get("reporting_mode").map_err(storage)?)?,
                status: CampaignStatus::from_stored(&text(&row, "status")?)
                    .ok_or(Error::Internal)?,
                launch: text(&row, "launch_date")?,
                send_by: text(&row, "send_by_date")?,
                complete_by: row.try_get("complete_by").map_err(storage)?,
                completed: text(&row, "completed_date")?,
                revision: row.try_get("revision").map_err(storage)?,
                url: text(&row, "url")?,
                template: CampaignResource {
                    id: row
                        .try_get::<Option<i64>, _>("template_id")
                        .map_err(storage)?
                        .unwrap_or(0),
                    name: row.try_get("template_name").map_err(storage)?,
                },
                page: CampaignResource {
                    id: row
                        .try_get::<Option<i64>, _>("page_id")
                        .map_err(storage)?
                        .unwrap_or(0),
                    name: row.try_get("page_name").map_err(storage)?,
                },
                profile: CampaignResource {
                    id: row
                        .try_get::<Option<i64>, _>("smtp_id")
                        .map_err(storage)?
                        .unwrap_or(0),
                    name: row.try_get("profile_name").map_err(storage)?,
                },
                subject: row.try_get("subject").map_err(storage)?,
                profile_sender: row.try_get("from_address").map_err(storage)?,
                template_sender: row.try_get("envelope_sender").map_err(storage)?,
                total: row.try_get("total").map_err(storage)?,
                working_hours: working_hours::decode(
                    row.try_get("working_hours").map_err(storage)?,
                )?,
                policy: policy_id
                    .map(|_| {
                        Ok::<_, Error>(InteractionPolicy {
                            track_opens: row.try_get("track_opens").map_err(storage)?,
                            redirect_url: text(&row, "redirect_url")?,
                            learning_page_id: row.try_get("learning_page_id").map_err(storage)?,
                        })
                    })
                    .transpose()?,
            })
        }
        #[async_trait::async_trait]
        impl Repository for Campaigns {
            async fn header(&self, caller: Identity, id: i64) -> Result<CampaignHeader, Error> {
                let mut tx = self.pool.begin().await.map_err(storage)?;
                provider::resources::authorize(&mut tx, caller, Permission::View).await?;
                let value = header(&mut tx, id).await?;
                tx.commit().await.map_err(storage)?;
                Ok(value)
            }

            async fn directory(
                &self,
                caller: Identity,
                filter: ruphish_application::campaign::directory::Filter,
                after: ruphish_application::campaign::directory::Cursor,
                limit: i64,
            ) -> Result<ruphish_application::campaign::directory::Page, Error> {
                self.management_directory(caller, filter, after, limit)
                    .await
            }
            async fn overview_filtered(
                &self,
                caller: Identity,
                after: i64,
                limit: i64,
                completed: Option<bool>,
            ) -> Result<CampaignOverview, Error> {
                let mut tx = provider::locks::snapshot(&self.pool)
                    .await
                    .map_err(storage)?;
                provider::resources::authorize(&mut tx, caller, Permission::View).await?;
                let limit = limit.clamp(1, 200);
                let mut ids: Vec<i64> = sqlx::query_scalar(dialect::sql("SELECT id FROM campaigns WHERE id>? AND (?=0 OR (?=1 AND status='Completed') OR (?=2 AND (status IS NULL OR status<>'Completed'))) ORDER BY id LIMIT ?"))
                .bind(after)
                .bind(completed.map(|v|if v{1i32}else{2}).unwrap_or(0))
                .bind(completed.map(|v|if v{1i32}else{2}).unwrap_or(0))
                .bind(completed.map(|v|if v{1i32}else{2}).unwrap_or(0))
                .bind(limit + 1)
                .fetch_all(&mut *tx)
                .await
                .map_err(storage)?;
                let has_more = ids.len() > limit as usize;
                ids.truncate(limit as usize);
                let next_after = ids.last().copied().filter(|_| has_more);
                let mut result = Vec::new();
                for id in ids {
                    result.push(header(&mut tx, id).await?);
                }
                dialect::commit(tx).await?;
                Ok(CampaignOverview {
                    items: result,
                    next_after,
                })
            }

            async fn prepare(
                &self,
                caller: Identity,
                input: &Create,
                now: i64,
            ) -> Result<Prepared, Error> {
                let mut tx = provider::locks::snapshot(&self.pool)
                    .await
                    .map_err(storage)?;
                provider::resources::authorize_review(&mut tx, caller).await?;
                let value =
                    prepare_authorized(&self.content_work, &mut tx, input, now, false).await?;
                dialect::commit(tx).await?;
                Ok(value)
            }
            async fn create(
                &self,
                caller: Identity,
                input: Create,
                now: i64,
            ) -> Result<ruphish_application::attribution::Saved<Campaign>, Error> {
                let mut tx = provider::locks::write(&self.pool).await.map_err(storage)?;
                let id = self.launch(&mut tx, caller, input, now, None).await?;
                let campaign = load(&mut tx, id).await?;
                let campaign = provider::attribution::saved(&mut tx, campaign).await?;
                dialect::commit(tx).await?;
                Ok(campaign)
            }
            async fn get(&self, caller: Identity, id: i64) -> Result<Campaign, Error> {
                let mut tx = provider::locks::snapshot(&self.pool)
                    .await
                    .map_err(storage)?;
                provider::resources::authorize(&mut tx, caller, Permission::View).await?;
                let v = load(&mut tx, id).await?;
                dialect::commit(tx).await?;
                Ok(v)
            }
            async fn list(&self, caller: Identity) -> Result<Vec<Campaign>, Error> {
                let mut tx = provider::locks::snapshot(&self.pool)
                    .await
                    .map_err(storage)?;
                provider::resources::authorize(&mut tx, caller, Permission::View).await?;
                let weight: i64 = sqlx::query_scalar(dialect::sql(
                    crate::campaigns::listing::QUERY
                        .replace("AS BIGINT", &format!("AS {}", dialect::BIGINT)),
                ))
                .fetch_one(&mut *tx)
                .await
                .map_err(storage)?;
                crate::campaigns::listing::check(weight)?;
                let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM campaigns  ORDER BY id")
                    .fetch_all(&mut *tx)
                    .await
                    .map_err(storage)?;
                let mut values = Vec::new();
                for id in ids {
                    values.push(load_aggregate(&mut tx, id, false).await?);
                }
                dialect::commit(tx).await?;
                Ok(values)
            }
            async fn complete(&self, caller: Identity, id: i64, now: i64) -> Result<(), Error> {
                let mut tx = provider::locks::write(&self.pool).await.map_err(storage)?;
                provider::resources::authorize(&mut tx, caller, Permission::Modify).await?;
                provider::locks::row(&mut tx, "campaigns", id)
                    .await
                    .map_err(storage)?;
                let exists: bool = sqlx::query_scalar(dialect::sql(
                    "SELECT EXISTS(SELECT 1 FROM campaigns WHERE id=? )",
                ))
                .bind(id)
                .fetch_one(&mut *tx)
                .await
                .map_err(storage)?;
                if !exists {
                    return Err(Error::NotFound("Campaign"));
                }
                complete_transaction(&mut tx, id, now).await?;
                dialect::commit(tx).await?;
                Ok(())
            }
            async fn set_completion_deadline(
                &self,
                caller: Identity,
                id: i64,
                revision: Option<i64>,
                complete_by: Option<i64>,
                now: i64,
            ) -> Result<ruphish_application::attribution::Saved<CampaignHeader>, Error> {
                let mut tx = provider::locks::write(&self.pool).await.map_err(storage)?;
                provider::resources::authorize(&mut tx, caller, Permission::Modify).await?;
                if !provider::locks::campaign(&mut tx, id, true)
                    .await
                    .map_err(storage)?
                {
                    return Err(Error::NotFound("Campaign"));
                }
                let current = header(&mut tx, id).await?;
                ruphish_application::campaign::deadline::validate(
                    &current,
                    revision,
                    complete_by,
                    now,
                )?;
                sqlx::query(dialect::sql(
                    "UPDATE campaigns SET complete_by=?,revision=revision+1 WHERE id=?",
                ))
                .bind(complete_by)
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
                provider::attribution::edit(&mut tx, "campaigns", id, caller.id, &stamp(now)?)
                    .await?;
                let saved = header(&mut tx, id).await?;
                let saved = provider::attribution::saved(&mut tx, saved).await?;
                dialect::commit(tx).await?;
                Ok(saved)
            }
            async fn delete(&self, caller: Identity, id: i64) -> Result<(), Error> {
                let mut tx = provider::locks::write(&self.pool).await.map_err(storage)?;
                provider::resources::authorize(&mut tx, caller, Permission::Modify).await?;
                provider::locks::row(&mut tx, "campaigns", id)
                    .await
                    .map_err(storage)?;
                let exists: bool = sqlx::query_scalar(dialect::sql(
                    "SELECT EXISTS(SELECT 1 FROM campaigns WHERE id=? )",
                ))
                .bind(id)
                .fetch_one(&mut *tx)
                .await
                .map_err(storage)?;
                if !exists {
                    return Err(Error::NotFound("Campaign"));
                }
                provider::events::remove_campaign(&mut tx, id)
                    .await
                    .map_err(storage)?;
                provider::participants::remove_campaign(&mut tx, id)
                    .await
                    .map_err(storage)?;
                for sql in [
                    "DELETE FROM ruphish_legacy_queue_issues WHERE mail_log_id IN (SELECT id FROM mail_logs WHERE campaign_id=?)",
                    "DELETE FROM ruphish_delivery_attempt WHERE result_id IN (SELECT id FROM results WHERE campaign_id=?)",
                    "DELETE FROM ruphish_delivery WHERE campaign_id=?",
                    "DELETE FROM ruphish_campaign_domains WHERE campaign_id=?",
                    "DELETE FROM ruphish_campaign_policy WHERE campaign_id=?",
                    "DELETE FROM ruphish_campaign_groups WHERE campaign_id=?",
                    "DELETE FROM results WHERE campaign_id=?",
                    "DELETE FROM mail_logs WHERE campaign_id=?",
                    "DELETE FROM campaigns WHERE id=?",
                ] {
                    sqlx::query(dialect::sql(sql))
                        .bind(id)
                        .execute(&mut *tx)
                        .await
                        .map_err(storage)?;
                }
                // Idempotency tombstones intentionally survive deletion: replay cannot relaunch.
                dialect::commit(tx).await?;
                Ok(())
            }
            async fn select_deliveries(
                &self,
                caller: Identity,
                id: i64,
                selection: DeliverySelection,
                limit: i64,
            ) -> Result<DeliveryView, Error> {
                let mut tx = provider::locks::snapshot(&self.pool)
                    .await
                    .map_err(storage)?;
                provider::resources::authorize(&mut tx, caller, Permission::View).await?;
                let exists: bool = sqlx::query_scalar(dialect::sql(
                    "SELECT EXISTS(SELECT 1 FROM campaigns WHERE id=? )",
                ))
                .bind(id)
                .fetch_one(&mut *tx)
                .await
                .map_err(storage)?;
                if !exists {
                    return Err(Error::NotFound("Campaign"));
                }
                let campaign = header(&mut tx, id).await?;
                let counts: Vec<(String, i64)> = sqlx::query_as(dialect::sql("SELECT state,count(*) FROM ruphish_delivery WHERE campaign_id=? GROUP BY state"))
                .bind(id)
                .fetch_all(&mut *tx)
                .await
                .map_err(storage)?;
                let counts = counts
                    .into_iter()
                    .map(|(state, count)| {
                        Ok((
                            DeliveryState::from_stored(&state).ok_or(Error::Internal)?,
                            count,
                        ))
                    })
                    .collect::<Result<_, Error>>()?;
                let limit = usize::try_from(limit.clamp(1, 200)).map_err(|_| Error::Internal)?;
                let page =
                    deliveries::page(&mut tx, id, campaign.reporting, selection, limit).await?;
                dialect::commit(tx).await?;
                Ok(DeliveryView {
                    next_cursor: page.next_cursor,
                    next_after: page.next_after,
                    campaign,
                    counts,
                    items: page.items,
                })
            }
            async fn delivery_attempts(
                &self,
                caller: Identity,
                campaign: i64,
                participant: &ruphish_domain::reporting::ParticipantReference,
                before: Option<i64>,
            ) -> Result<AttemptHistory, Error> {
                let mut tx = provider::locks::snapshot(&self.pool)
                    .await
                    .map_err(storage)?;
                provider::resources::authorize(&mut tx, caller, Permission::View).await?;
                let mode = header(&mut tx, campaign).await?.reporting;
                let (_, recipient) = provider::participants::select(
                    &mut tx,
                    ruphish_domain::reporting::CampaignId::new(campaign),
                    participant,
                )
                .await?;
                let (attempts, next_attempt) =
                    deliveries::history(&mut tx, mode, recipient, before).await?;
                dialect::commit(tx).await?;
                Ok(AttemptHistory {
                    participant: participant.clone(),
                    attempts,
                    next_attempt,
                })
            }
            async fn resolve(
                &self,
                caller: Identity,
                campaign: i64,
                participant: &ruphish_domain::reporting::ParticipantReference,
                generation: i64,
                action: &str,
                now: i64,
            ) -> Result<(), Error> {
                let mut tx = provider::locks::write(&self.pool).await.map_err(storage)?;
                provider::resources::authorize(&mut tx, caller, Permission::Modify).await?;
                provider::locks::row(&mut tx, "campaigns", campaign)
                    .await
                    .map_err(storage)?;
                let (participant, recipient) = provider::participants::select(
                    &mut tx,
                    ruphish_domain::reporting::CampaignId::new(campaign),
                    participant,
                )
                .await?;
                let result = recipient.get();
                let row=sqlx::query(dialect::sql("SELECT d.state,d.generation,c.smtp_id FROM ruphish_delivery d JOIN campaigns c ON c.id=d.campaign_id WHERE d.result_id=? AND d.campaign_id=?  AND c.status!='Completed'")).bind(result).bind(campaign).fetch_optional(&mut *tx).await.map_err(storage)?.ok_or(Error::NotFound("Delivery"))?;
                if row.try_get::<i64, _>("generation").map_err(storage)? != generation {
                    return Err(Error::Changed);
                }
                let state =
                    DeliveryState::from_stored(&text(&row, "state")?).ok_or(Error::Internal)?;
                let target = resolve_delivery(state, action)
                    .map_err(|error| Error::Invalid(error.to_string()))?;
                sqlx::query(dialect::sql("UPDATE ruphish_delivery SET state=?,generation=generation+1,lease_until=0,due=?,retries=0,code='' WHERE result_id=?")).bind(target.as_str()).bind(now).bind(result).execute(&mut *tx).await.map_err(storage)?;
                sqlx::query(dialect::sql(
                    "DELETE FROM ruphish_profile_cooldown WHERE profile_id=?",
                ))
                .bind(row.try_get::<i64, _>("smtp_id").map_err(storage)?)
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
                let time = stamp(now)?;
                let subject = crate::database::events::Subject::Participant(participant);
                let event = |kind| {
                    NewEvent::reconciliation(subject, &time, kind, action, caller.id)
                        .ok_or(Error::Internal)
                };
                if target == DeliveryState::Accepted {
                    let sent: bool = sqlx::query_scalar(dialect::sql("SELECT EXISTS(SELECT 1 FROM event_history WHERE campaign_id=? AND recipient_id=? AND message='Email Sent')"))
                        .bind(campaign).bind(result).fetch_one(&mut *tx).await.map_err(storage)?;
                    if !sent {
                        events::record(&mut tx, &event(EventKind::EmailSent)?)
                            .await
                            .map_err(storage)?;
                    }
                }
                events::record(&mut tx, &event(EventKind::DeliveryReconciled)?)
                    .await
                    .map_err(storage)?;
                dialect::commit(tx).await?;
                Ok(())
            }
        }

        impl Campaigns {
            /// Launch a campaign in the caller's write transaction, or find the one an earlier identical
            /// request created. The caller reads what it returns before committing.
            async fn launch(
                &self,
                tx: &mut dialect::Connection,
                caller: Identity,
                mut input: Create,
                now: i64,
                draft: Option<(i64, i64)>,
            ) -> Result<i64, Error> {
                provider::resources::authorize(tx, caller, Permission::Modify).await?;
                if draft.is_some() {
                    input.idempotency = None;
                }
                if let Some((id, revision)) = draft {
                    let saved = drafts::launching(tx, id).await?;
                    if let Some(campaign_id) = saved.campaign_id {
                        return Ok(campaign_id);
                    }
                    ruphish_application::campaign::drafts::validate_launch(
                        &saved, revision, &input, now,
                    )?;
                }
                if let Some(request) = &input.idempotency
                    && let Some(id) =
                        idempotency::lookup(tx, caller.id, Operation::Campaign, request).await?
                {
                    return Ok(id);
                }
                let p = prepare_authorized(&self.content_work, tx, &input, now, true).await?;
                let created = stamp(now)?;
                let launch = stamp(p.launch)?;
                let end = input
                    .schedule
                    .send_by
                    .map(stamp)
                    .transpose()?
                    .unwrap_or(ZERO.into());
                let status = if p.launch <= now {
                    "In progress"
                } else {
                    "Queued"
                };
                let insert = sqlx::query(dialect::insert("INSERT INTO campaigns(user_id,name,created_date,launch_date,send_by_date,completed_date,template_id,page_id,status,smtp_id,url,complete_by) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)")).bind(caller.id).bind(&input.name).bind(&created).bind(&launch).bind(end).bind(ZERO).bind(p.template.id).bind(p.page.id).bind(status).bind(p.profile.id).bind(&input.url).bind(input.schedule.complete_by);
                let id = dialect::inserted(insert, &mut *tx).await.map_err(storage)?;
                provider::attribution::edit(tx, "campaigns", id, caller.id, &created).await?;
                let frozen = crate::campaigns::snapshot::Snapshot::capture(
                    &p.template,
                    &p.page,
                    &p.profile,
                    p.learning.as_ref(),
                )?;
                let learning_public_id = p.learning.as_ref().map(|_| random()).transpose()?;
                sqlx::query(dialect::sql(
                    "UPDATE campaigns SET frozen_content=?,learning_public_id=? WHERE id=?",
                ))
                .bind(frozen.encode()?)
                .bind(learning_public_id)
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
                sqlx::query(dialect::sql(
                    "INSERT INTO ruphish_campaign_domains VALUES(?,?)",
                ))
                .bind(id)
                .bind(p.domain_id)
                .execute(&mut *tx)
                .await
                .map_err(storage)?;
                sqlx::query(dialect::sql("INSERT INTO ruphish_campaign_policy(campaign_id,redirect_url,learning_page_id,track_opens,reporting_mode,working_hours) VALUES(?,?,?,?,?,?)"))
                    .bind(id)
                    .bind(&p.policy.redirect_url)
                    .bind(p.policy.learning_page_id)
                    .bind(p.policy.track_opens)
                    .bind(input.reporting.as_str())
                    .bind(working_hours::encode(input.schedule.working_hours.as_ref())?)
                    .execute(&mut *tx)
                    .await
                    .map_err(storage)?;
                events::record(
                    tx,
                    &NewEvent::campaign_created(
                        ruphish_domain::reporting::CampaignId::new(id),
                        &created,
                    ),
                )
                .await
                .map_err(storage)?;
                let audience = crate::database::participants::addressees(
                    input.reporting,
                    p.recipients,
                    p.launch,
                    input.schedule.send_by,
                )?;
                provider::participants::launch(
                    tx,
                    ruphish_domain::reporting::CampaignId::new(id),
                    caller.id,
                    &audience,
                )
                .await?;
                if let Some(request) = &input.idempotency {
                    idempotency::remember(tx, caller.id, Operation::Campaign, request, id).await?;
                }
                for (index, g) in p.groups.iter().enumerate() {
                    sqlx::query(dialect::sql(
                        "INSERT INTO ruphish_campaign_groups VALUES(?,?,?)",
                    ))
                    .bind(id)
                    .bind(index as i64)
                    .bind(g.id)
                    .execute(&mut *tx)
                    .await
                    .map_err(storage)?;
                }
                if let Some((draft_id, _)) = draft {
                    sqlx::query(dialect::sql("UPDATE ruphish_campaign_drafts SET campaign_id=?,revision=revision+1,modified=? WHERE id=? ")).bind(id).bind(now).bind(draft_id).execute(&mut *tx).await.map_err(storage)?;
                    sqlx::query(dialect::sql(
                        "UPDATE ruphish_campaign_drafts SET edited_by=?,edited_at=? WHERE id=?",
                    ))
                    .bind(caller.id)
                    .bind(&created)
                    .bind(draft_id)
                    .execute(&mut *tx)
                    .await
                    .map_err(storage)?;
                }
                Ok(id)
            }
        }

        #[async_trait::async_trait]
        impl ruphish_application::campaign::deadline::Completion for Campaigns {
            async fn complete_due(&self, now: i64) -> Result<Option<i64>, Error> {
                let mut tx = provider::locks::write(&self.pool).await.map_err(storage)?;
                let due: Option<i64> = sqlx::query_scalar(provider::worker_sql::DUE_COMPLETION)
                    .bind(now)
                    .fetch_optional(&mut *tx)
                    .await
                    .map_err(storage)?;
                if let Some(id) = due {
                    complete_transaction(&mut tx, id, now).await?;
                }
                dialect::commit(tx).await?;
                Ok(due)
            }
        }

        /// Shared completion transition for operators, installation-wide actions and deadlines.
        pub(super) async fn complete_transaction(
            c: &mut dialect::Connection,
            id: i64,
            now: i64,
        ) -> Result<(), Error> {
            sqlx::query(dialect::sql("UPDATE campaigns SET status='Completed',completed_date=? WHERE id=? AND (status IS NULL OR status!='Completed')")).bind(stamp(now)?).bind(id).execute(&mut *c).await.map_err(storage)?;
            sqlx::query(dialect::sql("UPDATE ruphish_delivery_attempt SET state='cancelled',finished=? WHERE state='preparing' AND result_id IN (SELECT result_id FROM ruphish_delivery WHERE campaign_id=? AND state='preparing')")).bind(now).bind(id).execute(&mut *c).await.map_err(storage)?;
            sqlx::query(dialect::sql("UPDATE ruphish_delivery SET state='cancelled',generation=generation+1,lease_until=0 WHERE campaign_id=? AND state IN ('ready','retry','preparing','blocked')")).bind(id).execute(&mut *c).await.map_err(storage)?;
            sqlx::query(dialect::sql("DELETE FROM mail_logs WHERE campaign_id=?"))
                .bind(id)
                .execute(&mut *c)
                .await
                .map_err(storage)?;
            Ok(())
        }
    };
}
pub(crate) use repository;

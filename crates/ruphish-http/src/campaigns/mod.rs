//! Legacy campaign routes with explicit mutation permissions and additive UI metadata.

mod directory;
mod drafts;

use crate::attribution::Lookup;

use crate::response::{seconds_date, stored_date as date};
use crate::{
    auth::{AuthState, Context, Rejection, failure},
    resources::{encode, error, response},
};
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use ruphish_application::{
    campaign as app,
    reporting::{Mode, ParticipantReference},
    resources::{Error, Kind},
    validation::{Code, Report},
};
use ruphish_contracts::campaign as wire;
use ruphish_contracts::campaign::details;
use ruphish_contracts::campaign::reads;
use ruphish_contracts::campaign::workflow;
use ruphish_contracts::common::Timestamp;
use ruphish_contracts::errors::ErrorCode;
use ruphish_contracts::resources::details as resource;
fn now() -> i64 {
    ruphish_application::datetime::now().as_second()
}
const MAX_REQUEST_BYTES: usize = 1024 * 1024;

pub(crate) fn routes() -> Router<AuthState> {
    Router::new()
        .merge(drafts::routes())
        .route("/api/campaigns/directory", get(directory::list))
        .route("/api/campaigns", get(slash).post(slash))
        .route("/api/campaigns/", get(list).post(create))
        .route("/api/campaigns/prepare", post(prepare))
        .route("/api/campaigns/test", post(test))
        .route("/api/campaigns/{id}/draft", get(duplicate))
        .route("/api/campaigns/summary", get(summaries))
        .route("/api/campaigns/overview", get(overview))
        .route("/api/campaigns/{id}", get(read).delete(delete))
        .route("/api/campaigns/{id}/summary", get(summary))
        .route("/api/campaigns/{id}/context", get(context))
        .route("/api/campaigns/{id}/complete", post(complete))
        .route(
            "/api/campaigns/{id}/completion-deadline",
            put(set_deadline).delete(remove_deadline),
        )
        .route("/api/campaigns/{id}/delivery", get(deliveries))
        .route(
            "/api/campaigns/{id}/delivery/{participant}/attempts",
            get(delivery_attempts),
        )
        .route("/api/campaigns/{id}/delivery/{participant}", post(resolve))
        .layer(DefaultBodyLimit::max(MAX_REQUEST_BYTES))
}
async fn slash(context: Context) -> Result<Response, Rejection> {
    context.api(None).await?;
    Ok((
        StatusCode::MOVED_PERMANENTLY,
        [(
            header::LOCATION,
            format!(
                "/api/campaigns/{}",
                context
                    .uri
                    .query()
                    .map(|s| format!("?{s}"))
                    .unwrap_or_default()
            ),
        )],
    )
        .into_response())
}
fn encode_participants(
    c: &app::Campaign,
    now: i64,
) -> Result<Vec<details::Participant>, Rejection> {
    let progress = c.progress(now);
    c.participants
        .iter()
        .map(|p| {
            let progress = progress.get(&p.id).ok_or_else(|| error(Error::Internal))?;
            Ok(details::Participant {
                participant: p.view.clone(),
                position: p.position.clone(),
                status: progress.status.into(),
                reported: progress.evidence.reported,
                send_date: seconds_date(progress.send_date),
                modified_date: progress.modified_date.and_then(seconds_date),
            })
        })
        .collect()
}
fn attributions(
    c: &app::Campaign,
) -> impl Iterator<Item = &ruphish_application::attribution::Attribution> {
    std::iter::once(&c.attribution).chain(
        c.resources
            .iter()
            .chain(c.groups.iter())
            .map(|r| &r.attribution),
    )
}
fn metadata(c: &app::Campaign, lookup: &Lookup) -> details::Metadata {
    details::Metadata {
        attribution: lookup.resolve(&c.attribution),
        track_opens: c.policy.as_ref().is_none_or(|p| p.track_opens),
        id: c.id,
        name: c.name.clone(),
        status: c.status,
        created_date: date(&c.created),
        launch_date: date(&c.launch),
        send_by_date: date(&c.send_by),
        complete_by_date: c.complete_by.and_then(seconds_date),
        revision: c.revision,
        completed_date: date(&c.completed),
    }
}
fn encode_campaign(
    c: &app::Campaign,
    lookup: &Lookup,
    now: i64,
) -> Result<details::Campaign, Rejection> {
    let (mut template, mut page, mut smtp) = (None, None, None);
    for r in &c.resources {
        let resource::Resource { metadata, content } = encode(r, lookup);
        match content {
            resource::Content::Template(content) => {
                template = Some(resource::Resource { metadata, content })
            }
            resource::Content::Page(content) => {
                page = Some(resource::Resource { metadata, content })
            }
            resource::Content::Profile(content) => {
                smtp = Some(resource::Resource { metadata, content })
            }
            _ => return Err(error(Error::Internal)),
        }
    }
    Ok(details::Campaign {
        metadata: metadata(c, lookup),
        url: c.url.clone(),
        template: template.ok_or_else(|| error(Error::Internal))?,
        page: page.ok_or_else(|| error(Error::Internal))?,
        smtp: smtp.ok_or_else(|| error(Error::Internal))?,
        working_hours: c.working_hours.as_ref().map(Into::into),
        reporting_mode: c.reporting,
        participants: encode_participants(c, now)?,
        timeline: c
            .events
            .iter()
            .map(|e| details::Event {
                campaign_id: c.id,
                participant: e.view.clone(),
                client: e.client,
                time: date(&e.time),
                message: e.message.clone(),
                details: e.details.clone(),
            })
            .collect(),
        groups: None,
    })
}
fn encode_summary(c: &app::Campaign, lookup: &Lookup, now: i64) -> details::Summary {
    let progress = c.progress(now);
    let [sent, opened, clicked, submitted, reported] = app::progression(&progress);
    // Delivery problems stay counted when the recipient also has engagement events.
    let failed = progress
        .values()
        .filter(|p| p.delivery.is_problem())
        .count();
    details::Summary {
        metadata: metadata(c, lookup),
        reporting_mode: c.reporting,
        stats: details::Counts {
            total: progress.len(),
            sent,
            opened,
            clicked,
            submitted_data: submitted,
            email_reported: reported,
            error: failed,
        },
    }
}
fn decode(context: &Context, bytes: &[u8]) -> Result<app::Create, Rejection> {
    let input: wire::Create = ruphish_contracts::common::decode_request(bytes, MAX_REQUEST_BYTES)
        .map_err(|_| {
        failure(
            StatusCode::BAD_REQUEST,
            ErrorCode::RequestInvalid,
            "Invalid JSON structure",
        )
    })?;
    command(context, input)
}
fn command(context: &Context, input: wire::Create) -> Result<app::Create, Rejection> {
    let boundaries = [
        Boundary::new("launch", &input.launch_date, &input.launch_local),
        Boundary::new("send_by", &input.send_by_date, &input.send_by_local),
        Boundary::new(
            "complete_by",
            &input.complete_by_date,
            &input.complete_by_local,
        ),
    ];
    let mut report = Report::default();
    for boundary in &boundaries {
        boundary.check(&mut report);
    }
    report.finish().map_err(|r| error(Error::Validation(r)))?;
    let idempotency = creation_key(context, &input)?;
    let select = |s: wire::ReviewedResource| app::Selection {
        id: s.id,
        revision: s.revision,
    };
    let working_hours = input
        .working_hours
        .as_ref()
        .map(|hours| hours.policy())
        .transpose()
        .map_err(|report| error(Error::Validation(report)))?;
    let [launch, send_by, complete_by] = boundaries;
    let schedule = app::Schedule {
        launch: launch.resolve(context)?,
        send_by: send_by.resolve(context)?,
        complete_by: complete_by.resolve(context)?,
        working_hours,
    };
    let p = input.policy.unwrap_or_default();
    Ok(app::Create {
        learning_revision: input.learning_revision,
        name: input.name,
        groups: input.selection.groups.into_iter().map(select).collect(),
        template: select(input.selection.template),
        page: select(input.selection.page),
        profile: select(input.selection.smtp),
        url: input.url,
        schedule,
        policy: app::Overrides {
            track_opens: p.track_opens,
            redirect_url: p.redirect_url,
            learning_page_id: p.learning_page_id,
        },
        idempotency,
        reporting: input.reporting_mode,
    })
}
/// One schedule time, given either as an instant or as a local time.
struct Boundary {
    name: &'static str,
    date: Option<Timestamp>,
    local: Option<wire::LocalTime>,
}
impl Boundary {
    fn new(name: &'static str, date: &Option<Timestamp>, local: &Option<wire::LocalTime>) -> Self {
        Self {
            name,
            date: date.clone(),
            local: local.clone(),
        }
    }
    fn local_field(&self) -> String {
        format!("{}_local.local", self.name)
    }
    fn check(&self, report: &mut Report) {
        if self.date.is_some() && self.local.is_some() {
            for field in [format!("{}_date", self.name), self.local_field()] {
                report.reject(
                    field,
                    Code::Invalid,
                    "Supply either an absolute or a local time for each schedule boundary",
                );
            }
        }
    }
    fn resolve(self, context: &Context) -> Result<Option<i64>, Rejection> {
        let Some(local) = &self.local else {
            return Ok(self.date.map(|date| date.0.as_second()));
        };
        context
            .campaigns()
            .resolve_time(&local.local, &local.time_zone)
            .map(Some)
            .map_err(|e| error(e.at(self.local_field())))
    }
}
fn launch_error(e: Error) -> Rejection {
    match e {
        Error::NotFound(kind) => {
            let message = if kind == "SMTP" {
                "Sending profile not found".into()
            } else {
                format!("{kind} not found")
            };
            let mut report = ruphish_application::validation::Report::default();
            let field = match kind {
                "SMTP" => "selection.smtp.id",
                "Template" => "selection.template.id",
                "Page" => "selection.page.id",
                "Group" => "selection.groups",
                "Learning page" => "policy.learning_page_id",
                _ => "url",
            };
            report.reject(
                field,
                ruphish_application::validation::Code::Unavailable,
                "Resource not found",
            );
            failure(
                StatusCode::BAD_REQUEST,
                ErrorCode::ResourceNotFound,
                &message,
            )
            .with_validation(&report)
        }
        other => error(other),
    }
}
async fn prepare(context: Context, body: Bytes) -> Result<Response, Rejection> {
    prepare_inner(context, body, false).await
}
async fn prepare_inner(context: Context, body: Bytes, draft: bool) -> Result<Response, Rejection> {
    let user = context.api(None).await?;
    let input = decode(&context, &body)?;
    if draft && input.schedule.launch_passed(now()) {
        return Err(error(Error::DraftSchedulePast));
    }

    let p = context
        .campaigns()
        .prepare(user.identity, &input, now())
        .await
        .map_err(launch_error)?;
    let selected = |r: &ruphish_application::resources::Resource| workflow::ReviewedResource {
        id: r.id,
        name: r.name.clone(),
        revision: r.revision.to_string(),
    };
    let attributes =
        |r: &ruphish_application::resources::Recipient| workflow::RecipientAttributes {
            first_name: r.first_name.clone(),
            last_name: r.last_name.clone(),
            position: r.position.clone(),
        };
    let total: usize = p.groups.iter().map(|g| g.recipient_count).sum();
    let selection = workflow::Selection {
        groups: p
            .groups
            .iter()
            .map(|g| workflow::ReviewedResource {
                id: g.id,
                name: g.name.clone(),
                revision: g.revision.to_string(),
            })
            .collect(),
        template: selected(&p.template),
        page: selected(&p.page),
        smtp: selected(&p.profile),
    };
    let conflicts = p
        .conflicts
        .iter()
        .map(|(kept, discarded)| workflow::Conflict {
            email: kept.email.clone(),
            kept: attributes(kept),
            discarded: attributes(discarded),
        })
        .collect();
    let count = p.recipients.len();
    let conflict_count = p.conflict_count;
    let launch_date = p.launch;
    let first_eligible_date = input
        .schedule
        .first_eligible(launch_date.max(now()))
        .map_err(|report| error(Error::Validation(report)))?;
    let policy = read_policy(&p.policy);
    let learning_revision = p.learning.as_ref().map(|r| r.revision.to_string());
    let warnings = if let ruphish_application::resources::Content::Page(page) = &p.page.content {
        crate::resources::warnings(
            context
                .resources()
                .page_warnings(&page.html)
                .await
                .map_err(error)?,
        )
    } else {
        Vec::new()
    };
    let preview = context
        .delivery()
        .review_campaign(p, input.url)
        .await
        .map_err(error)?;
    response(
        StatusCode::OK,
        &workflow::Review {
            learning_revision,
            warnings,
            total: count,
            duplicate_count: total - count,
            launch_date,
            send_by_date: input.schedule.send_by,
            complete_by_date: input.schedule.complete_by,
            selection,
            policy,
            working_hours: input.schedule.working_hours.as_ref().map(Into::into),
            first_eligible_date,
            reporting_mode: input.reporting,
            mailer_enabled: context.mailer_enabled(),
            conflict_count,
            conflicts,
            preview: workflow::Preview {
                subject: preview.subject,
                html: preview.html,
                text: preview.text,
                visible_sender: preview.visible_sender,
                transport_sender: preview.transport_sender,
            },
        },
        None,
    )
}

async fn create(context: Context, body: Bytes) -> Result<Response, Rejection> {
    let user = context.api(None).await?;
    let input = decode(&context, &body)?;
    let now = now();
    let campaign = context
        .campaigns()
        .create(user.identity, input, now)
        .await
        .map_err(launch_error)?;
    let lookup = Lookup::from_identities(campaign.identities);
    let campaign = campaign.record;
    let mut value = encode_campaign(&campaign, &lookup, now)?;
    value.timeline.clear();
    // Group membership is identity.
    if campaign.reporting == Mode::Identified {
        value.groups = Some(
            campaign
                .groups
                .iter()
                .map(|group| {
                    let resource::Resource { metadata, content } = encode(group, &lookup);
                    match content {
                        resource::Content::Group(content) => {
                            Ok(resource::Resource { metadata, content })
                        }
                        _ => Err(error(Error::Internal)),
                    }
                })
                .collect::<Result<Vec<_>, _>>()?,
        );
    }
    response(StatusCode::CREATED, &value, None)
}
async fn list(context: Context) -> Result<Response, Rejection> {
    let user = context.api(None).await?;
    let permit = context.campaign_list_permit()?;
    let rows = context
        .campaigns()
        .list(user.identity)
        .await
        .map_err(error)?;
    let lookup = Lookup::load(&context, rows.iter().flat_map(attributions)).await?;
    let now = now();
    let response = response(
        StatusCode::OK,
        &rows
            .iter()
            .map(|v| encode_campaign(v, &lookup, now))
            .collect::<Result<Vec<_>, _>>()?,
        None,
    )?;
    // Retain admission until the body is consumed or the client disconnects.
    // Slow readers must not accumulate unlimited already-serialized lists.
    use futures_util::StreamExt;
    let (parts, body) = response.into_parts();
    let stream = body.into_data_stream().map(move |frame| {
        let _keep_alive = &permit;
        frame
    });
    Ok(Response::from_parts(
        parts,
        axum::body::Body::from_stream(stream),
    ))
}
async fn read(context: Context, Path(id): Path<i64>) -> Result<Response, Rejection> {
    let user = context.api(None).await?;
    let c = context
        .campaigns()
        .get(user.identity, id)
        .await
        .map_err(error)?;
    let lookup = Lookup::load(&context, attributions(&c)).await?;
    response(StatusCode::OK, &encode_campaign(&c, &lookup, now())?, None)
}
async fn context(context: Context, Path(id): Path<i64>) -> Result<Response, Rejection> {
    let user = context.api(None).await?;
    let campaign = context
        .campaigns()
        .header(user.identity, id)
        .await
        .map_err(error)?;
    let lookup = Lookup::load(&context, [&campaign.attribution]).await?;
    response(
        StatusCode::OK,
        &encode_header(&campaign, &lookup),
        Some(&campaign.revision.to_string()),
    )
}
async fn summary(context: Context, Path(id): Path<i64>) -> Result<Response, Rejection> {
    let user = context.api(None).await?;
    let c = context
        .campaigns()
        .get(user.identity, id)
        .await
        .map_err(error)?;
    let lookup = Lookup::load(&context, attributions(&c)).await?;
    response(StatusCode::OK, &encode_summary(&c, &lookup, now()), None)
}
async fn summaries(context: Context) -> Result<Response, Rejection> {
    let user = context.api(None).await?;
    let rows = context
        .campaigns()
        .list(user.identity)
        .await
        .map_err(error)?;
    let lookup = Lookup::load(&context, rows.iter().map(|v| &v.attribution)).await?;
    let now = now();
    response(
        StatusCode::OK,
        &details::Summaries {
            total: rows.len(),
            campaigns: rows
                .iter()
                .map(|v| encode_summary(v, &lookup, now))
                .collect(),
        },
        None,
    )
}
async fn complete(context: Context, Path(id): Path<i64>) -> Result<Response, Rejection> {
    let user = context.api(None).await?;
    context
        .campaigns()
        .complete(user.identity, id, now())
        .await
        .map_err(error)?;
    response(
        StatusCode::OK,
        &ruphish_contracts::common::Envelope::<()> {
            success: true,
            message: "Campaign completed successfully!".into(),
            data: None,
        },
        None,
    )
}
async fn set_deadline(
    context: Context,
    Path(id): Path<i64>,
    body: Bytes,
) -> Result<Response, Rejection> {
    let user = context.api(None).await?;
    let input: wire::CompletionDeadline =
        ruphish_contracts::common::decode_request(&body, MAX_REQUEST_BYTES).map_err(|_| {
            failure(
                StatusCode::BAD_REQUEST,
                ErrorCode::RequestInvalid,
                "Invalid JSON structure",
            )
        })?;
    let deadline = Boundary::new(
        "complete_by",
        &input.complete_by_date,
        &input.complete_by_local,
    );
    let mut report = Report::default();
    deadline.check(&mut report);
    if deadline.date.is_none() && deadline.local.is_none() {
        report.reject(
            deadline.local_field(),
            Code::Required,
            "Choose a completion deadline",
        );
    }
    report.finish().map_err(|r| error(Error::Validation(r)))?;
    let deadline = deadline.resolve(&context)?;
    save_deadline(&context, user.identity, id, deadline).await
}
async fn remove_deadline(context: Context, Path(id): Path<i64>) -> Result<Response, Rejection> {
    let user = context.api(None).await?;
    save_deadline(&context, user.identity, id, None).await
}
async fn save_deadline(
    context: &Context,
    caller: ruphish_application::auth::Identity,
    id: i64,
    deadline: Option<i64>,
) -> Result<Response, Rejection> {
    let revision = crate::revision::optional(&context.headers)?;
    let saved = context
        .campaigns()
        .set_completion_deadline(caller, id, revision, deadline, now())
        .await
        .map_err(error)?;
    let lookup = Lookup::from_identities(saved.identities);
    response(
        StatusCode::OK,
        &encode_header(&saved.record, &lookup),
        Some(&saved.record.revision.to_string()),
    )
}
async fn delete(context: Context, Path(id): Path<i64>) -> Result<Response, Rejection> {
    let user = context.api(None).await?;
    context
        .campaigns()
        .delete(user.identity, id)
        .await
        .map_err(error)?;
    response(
        StatusCode::OK,
        &ruphish_contracts::common::Envelope::<()> {
            success: true,
            message: "Campaign deleted successfully!".into(),
            data: None,
        },
        None,
    )
}
use ruphish_contracts::campaign::request::OverviewPage as Page;
fn read_policy(p: &app::InteractionPolicy) -> reads::Policy {
    reads::Policy {
        track_opens: p.track_opens,
        redirect_url: p.redirect_url.clone(),
        learning_page_id: p.learning_page_id,
    }
}
fn encode_header(c: &app::CampaignHeader, lookup: &Lookup) -> reads::Header {
    let resource = |r: &app::CampaignResource| reads::Resource {
        id: r.id,
        name: r.name.clone(),
    };
    reads::Header {
        attribution: lookup.resolve(&c.attribution),
        id: c.id,
        name: c.name.clone(),
        reporting_mode: c.reporting,
        status: c.status,
        launch_date: date(&c.launch),
        send_by_date: date(&c.send_by),
        complete_by_date: c.complete_by.and_then(seconds_date),
        completed_date: date(&c.completed),
        revision: c.revision,
        url: c.url.clone(),
        template: resource(&c.template),
        page: resource(&c.page),
        smtp: resource(&c.profile),
        subject: c.subject.clone(),
        profile_sender: c.profile_sender.clone(),
        template_sender: c.template_sender.clone(),
        total: c.total,
        policy: c.policy.as_ref().map(read_policy),
        working_hours: c.working_hours.as_ref().map(Into::into),
        domain_id: c.domain_id,
        domain_block: c.domain_block.clone(),
    }
}
async fn overview(context: Context, Query(page): Query<Page>) -> Result<Response, Rejection> {
    let user = context.api(None).await?;
    let rows = context
        .campaigns()
        .overview_filtered(
            user.identity,
            page.after,
            page.limit.unwrap_or(50),
            page.completed,
        )
        .await
        .map_err(error)?;
    let lookup = Lookup::load(&context, rows.items.iter().map(|v| &v.attribution)).await?;
    response(
        StatusCode::OK,
        &reads::Overview {
            items: rows
                .items
                .iter()
                .map(|v| encode_header(v, &lookup))
                .collect(),
            next_after: rows.next_after,
            mailer_enabled: context.mailer_enabled(),
        },
        None,
    )
}
use ruphish_contracts::campaign::request::DeliveryPage;
async fn deliveries(
    context: Context,
    Path(id): Path<i64>,
    query: Result<Query<DeliveryPage>, axum::extract::rejection::QueryRejection>,
) -> Result<Response, Rejection> {
    let user = context.api(None).await?;
    let invalid = || error(Error::Invalid("Invalid delivery page query".into()));
    let Query(page) = query.map_err(|_| invalid())?;
    let selection = if let Some(participant) = &page.participant {
        if page.after != 0
            || page.limit.is_some()
            || page.sort.is_some()
            || page.order.is_some()
            || !page.cursor.is_empty()
        {
            return Err(invalid());
        }
        app::DeliverySelection::Participant(
            ParticipantReference::parse(participant).ok_or_else(invalid)?,
        )
    } else if let Some(sort) = page.sort {
        if page.after != 0 || page.limit.is_some_and(|limit| !(1..=200).contains(&limit)) {
            return Err(invalid());
        }
        app::DeliverySelection::Sorted(directory::sorted_page(
            sort,
            page.order.unwrap_or_default(),
            format!("delivery:{}:{id}", user.identity.id),
            &page.cursor,
        )?)
    } else {
        if !page.cursor.is_empty() || page.order.is_some() {
            return Err(invalid());
        }
        app::DeliverySelection::After(page.after)
    };
    let view = context
        .campaigns()
        .select_deliveries(user.identity, id, selection, page.limit.unwrap_or(50))
        .await
        .map_err(error)?;
    let campaign = &view.campaign;
    let lookup = Lookup::load(&context, [&campaign.attribution]).await?;
    let value = reads::Delivery {
        campaign: encode_header(campaign, &lookup),
        counts: view.counts.into_iter().collect(),
        items: view
            .items
            .iter()
            .map(|r| reads::DeliveryRow {
                participant: r.participant.clone(),
                attempt_count: r.attempt_count,
                state: r.state,
                due: r.due,
                retries: r.retries,
                generation: r.generation,
                code: r.code.clone(),
                attempts: r.attempts.iter().map(encode_attempt).collect(),
            })
            .collect(),
        next_after: view.next_after,
        next_cursor: view.next_cursor,
        policy: campaign.policy.as_ref().map(read_policy),
        mailer_enabled: context.mailer_enabled(),
    };
    response(StatusCode::OK, &value, None)
}
use ruphish_contracts::campaign::request::HistoryPage;
async fn delivery_attempts(
    context: Context,
    Path((campaign, participant)): Path<(i64, String)>,
    Query(page): Query<HistoryPage>,
) -> Result<Response, Rejection> {
    let user = context.api(None).await?;
    let participant = crate::event_edit::reference(&participant)?;
    let history = context
        .campaigns()
        .delivery_attempts(user.identity, campaign, &participant, page.before)
        .await
        .map_err(error)?;
    response(
        StatusCode::OK,
        &reads::Attempts {
            participant: history.participant.as_str().to_owned(),
            attempts: history.attempts.iter().map(encode_attempt).collect(),
            next_attempt: history.next_attempt,
        },
        None,
    )
}
fn encode_attempt(a: &app::Attempt) -> reads::Attempt {
    reads::Attempt {
        generation: a.generation,
        started: a.started,
        finished: a.finished,
        state: a.state,
        stage: a.stage.clone(),
        smtp_code: a.smtp_code,
        message_id: a.message_id.clone(),
    }
}

use ruphish_contracts::campaign::request::Resolve;
async fn resolve(
    context: Context,
    Path((campaign, participant)): Path<(i64, String)>,
    body: Bytes,
) -> Result<Response, Rejection> {
    let user = context.api(None).await?;
    let participant = crate::event_edit::reference(&participant)?;
    let r: Resolve =
        ruphish_contracts::common::decode_request(&body, MAX_REQUEST_BYTES).map_err(|_| {
            failure(
                StatusCode::BAD_REQUEST,
                ErrorCode::DeliveryActionInvalid,
                "Invalid delivery action",
            )
        })?;
    context
        .campaigns()
        .resolve(
            user.identity,
            campaign,
            &participant,
            r.generation,
            &r.action,
            now(),
        )
        .await
        .map_err(error)?;
    response(
        StatusCode::OK,
        &ruphish_contracts::common::Envelope::<()> {
            success: true,
            message: "Delivery updated".into(),
            data: None,
        },
        None,
    )
}

async fn test(context: Context, body: Bytes) -> Result<Response, Rejection> {
    let user = context.api(None).await?;
    let request: wire::Test = ruphish_contracts::common::decode_request(&body, MAX_REQUEST_BYTES)
        .map_err(|_| {
        failure(
            StatusCode::BAD_REQUEST,
            ErrorCode::RequestInvalid,
            "Invalid test request",
        )
    })?;
    let input = command(&context, request.campaign)?;
    let recipient = ruphish_application::resources::Recipient {
        email: request.email,
        first_name: "Sample".into(),
        last_name: "Recipient".into(),
        position: "Training".into(),
    };
    let prepared = context
        .campaigns()
        .prepare(user.identity, &input, now())
        .await
        .map_err(launch_error)?;
    context
        .delivery()
        .test_campaign(user.identity, prepared, recipient, input.url)
        .await
        .map_err(error)?;
    response(
        StatusCode::OK,
        &ruphish_contracts::common::Envelope::<()> {
            success: true,
            message: "Accepted by SMTP server".into(),
            data: None,
        },
        None,
    )
}
async fn duplicate(context: Context, Path(id): Path<i64>) -> Result<Response, Rejection> {
    let user = context.api(None).await?;
    let campaign = context
        .campaigns()
        .get(user.identity, id)
        .await
        .map_err(error)?;
    let mut selection = workflow::Selection {
        groups: campaign
            .groups
            .iter()
            .map(|r| workflow::Reference { id: r.id })
            .collect(),
        template: workflow::Reference { id: 0 },
        page: workflow::Reference { id: 0 },
        smtp: workflow::Reference { id: 0 },
    };
    for resource in &campaign.resources {
        let selected = match resource.kind() {
            Kind::Template => &mut selection.template,
            Kind::Page => &mut selection.page,
            Kind::Profile => &mut selection.smtp,
            Kind::Group | Kind::LearningPage => continue,
        };
        selected.id = resource.id;
    }
    response(
        StatusCode::OK,
        &workflow::Duplicate {
            name: format!("{} (copy)", campaign.name),
            url: campaign.url,
            selection,
            policy: campaign.policy.as_ref().map(read_policy),
            working_hours: campaign.working_hours.as_ref().map(Into::into),
            reporting_mode: campaign.reporting,
        },
        None,
    )
}

/// Shared header validation and canonical typed-request fingerprinting.
fn creation_key<T: serde::Serialize>(
    context: &Context,
    input: &T,
) -> Result<Option<(String, String)>, Rejection> {
    use sha2::{Digest, Sha256};
    let Some(key) = context.headers.get("idempotency-key") else {
        return Ok(None);
    };
    let invalid = || {
        failure(
            StatusCode::BAD_REQUEST,
            ErrorCode::IdempotencyKeyInvalid,
            "Invalid idempotency key",
        )
    };
    let key = key.to_str().map_err(|_| invalid())?;
    app::idempotency::validate(key).map_err(|_| invalid())?;
    let bytes = serde_json::to_vec(input).map_err(|_| error(Error::Internal))?;
    Ok(Some((key.to_owned(), hex::encode(Sha256::digest(bytes)))))
}

//! Shared domain and integration reads and their mutation dependencies.
use crate::api::client::Api;
use crate::api::error::ApiError;
use crate::api::query::{POLL, Query};
use crate::campaigns::queries::CampaignQueries;
use crate::integrations::Kind;
use crate::integrations::Record;
use crate::overview::queries::OverviewQueries;
use leptos::prelude::*;
use leptos_fetch::QueryClient;
use ruphish_contracts::{
    auth::UserSummary,
    domains::Domain,
    integrations::{Mailbox, Webhook},
};
use serde_json::Value;

#[derive(Clone, Copy)]
pub(crate) struct ManagementQueries {
    overview: OverviewQueries,
    campaigns: CampaignQueries,
    pub settings: Query<(), ruphish_contracts::settings::Settings>,
    pub profile_tests: Query<i64, ruphish_contracts::profile_diagnostics::History>,
    pub users: Query<(), Vec<UserSummary>>,
    pub starters: Query<(), Vec<ruphish_contracts::starter_templates::Summary>>,
    pub starter: Query<String, ruphish_contracts::starter_templates::Entry>,
    pub domains: Query<(), Vec<Domain>>,
    pub validated_domains: Query<(), Vec<Domain>>,
    pub domain: Query<i64, Domain>,
    pub integrations: Query<Kind, Vec<Record>>,
    pub integration: Query<(Kind, i64), Record>,
}

impl ManagementQueries {
    pub fn provide(api: Api, client: QueryClient) {
        provide_context(Self {
            overview: expect_context(),
            campaigns: expect_context(),
            profile_tests: Query::new(client, move |id| async move {
                api.read(&format!("/api/smtp/{id}/tests")).await
            })
            .with_interval(
                |history: &ruphish_contracts::profile_diagnostics::History| {
                    history.summary.active.is_some().then_some(POLL)
                },
            ),
            settings: Query::new(
                client,
                move |()| async move { api.read("/api/settings").await },
            ),
            users: Query::new(
                client,
                move |()| async move { api.read("/api/users/").await },
            ),
            starters: Query::new(client, move |()| async move {
                api.read("/api/starter-templates/").await
            }),
            starter: Query::new(client, move |id: String| async move {
                api.read(&format!("/api/starter-templates/{id}")).await
            }),
            domains: Query::new(
                client,
                move |()| async move { api.read("/api/domains/").await },
            ),
            validated_domains: Query::new(client, move |()| async move {
                api.read("/api/domains/validated/").await
            }),
            domain: Query::new(
                client,
                move |id| async move { Self::read_domain(api, id).await },
            )
            // A running check is worth following closely.
            .with_interval(|domain: &Domain| {
                let seconds = if domain.active_check.is_some() { 2 } else { 10 };
                Some(std::time::Duration::from_secs(seconds))
            }),
            integrations: Query::new(client, move |kind: Kind| async move {
                let path = format!("{}/", kind.api());
                if kind.webhook() {
                    let rows: Vec<Webhook> = api.read(&path).await?;
                    Ok(rows.into_iter().map(Record::Webhook).collect())
                } else {
                    let rows: Vec<Mailbox> = api.read(&path).await?;
                    Ok(rows.into_iter().map(Record::Mailbox).collect())
                }
            }),
            integration: Query::new(client, move |(kind, id): (Kind, i64)| async move {
                Self::read_integration(api, kind, id).await
            }),
        });
    }

    pub async fn read_domain(api: Api, id: i64) -> Result<Domain, ApiError> {
        let value = api.get(&format!("/api/domains/{id}")).await?;
        Self::validate_domain(api, value, Some(id))
    }

    pub fn validate_domain(
        api: Api,
        value: Value,
        expected_id: Option<i64>,
    ) -> Result<Domain, ApiError> {
        let value: Domain = serde_json::from_value(value).map_err(|_| api.invalid_read_err())?;
        if value.id <= 0 || expected_id.is_some_and(|id| id != value.id) {
            return Err(api.invalid_read_err());
        }
        Ok(value)
    }

    pub async fn read_integration(api: Api, kind: Kind, id: i64) -> Result<Record, ApiError> {
        let path = format!("{}/{id}", kind.api());
        let value = api.get(&path).await?;
        Self::validate_integration(api, kind, value, Some(id))
    }

    pub fn validate_integration(
        api: Api,
        kind: Kind,
        value: Value,
        expected_id: Option<i64>,
    ) -> Result<Record, ApiError> {
        if value["id"]
            .as_i64()
            .is_none_or(|id| id <= 0 || expected_id.is_some_and(|expected| expected != id))
        {
            return Err(api.invalid_read_err());
        }
        if kind.webhook() {
            serde_json::from_value::<Webhook>(value)
                .map(Record::Webhook)
                .map_err(|_| api.invalid_read_err())
        } else {
            serde_json::from_value::<Mailbox>(value)
                .map(Record::Mailbox)
                .map_err(|_| api.invalid_read_err())
        }
    }

    pub fn policy_changed(self) {
        self.profile_tests.invalidate_where(|_| true);
        self.domain_dependencies_changed();
        self.domain.invalidate_where(|_| true);
        self.integrations.invalidate_where(|_| true);
        self.integration.invalidate_where(|_| true);
        self.campaigns.directory.invalidate_where(|_| true);
        self.campaigns.delivery.invalidate_where(|_| true);
        self.campaigns.results.invalidate_where(|_| true);
        self.overview.campaigns_changed();
    }
    pub fn domain_verified(self, value: Domain) {
        let id = value.id;
        self.domain_dependencies_changed();
        self.domain.confirmed(id, |current| *current = value);
    }

    fn domain_dependencies_changed(self) {
        self.overview.inventory_changed();
        self.campaigns.resources_changed();
        self.domains.invalidate(());
        self.validated_domains.invalidate(());
    }

    pub fn domain_saved(self, id: i64) {
        self.domain_dependencies_changed();
        self.domain.invalidate(id);
    }

    pub fn domain_deleted(self, id: i64) {
        self.overview.inventory_changed();
        self.campaigns.resources_changed();
        self.domains
            .confirmed((), |rows| rows.retain(|row| row.id != id));
        self.domain.forget(id);
        self.validated_domains
            .confirmed((), |rows| rows.retain(|row| row.id != id));
    }

    pub fn integration_command(self, kind: Kind, id: i64, operation: &str, saved: Record) {
        if !kind.webhook() {
            self.overview.inventory_changed();
        }
        self.integrations.confirmed(kind, |rows| {
            if let Some(row) = rows.iter_mut().find(|row| row.id() == id) {
                *row = saved.clone();
            }
        });
        self.integration
            .confirmed((kind, id), |current| *current = saved);
        if !kind.webhook() && operation != "validate" {
            // Queued work can add report events. Revisited analysis and dashboard
            // queries must read the backend again instead of reusing fresh counts.
            self.campaigns.reporting_changed();
        }
    }

    pub fn integration_saved(self, kind: Kind, id: i64) {
        if !kind.webhook() {
            self.overview.inventory_changed();
        }
        self.integrations.invalidate(kind);
        self.integration.invalidate((kind, id));
    }

    pub fn integration_deleted(self, kind: Kind, id: i64) {
        if !kind.webhook() {
            self.overview.inventory_changed();
        }
        self.integrations
            .confirmed(kind, |rows| rows.retain(|row| row.id() != id));
        self.integration.forget((kind, id));
    }
}

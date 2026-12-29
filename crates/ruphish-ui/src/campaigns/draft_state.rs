//! Review and launch state prevents stale responses and accidental duplicate launches.
use ruphish_contracts::campaign::{Create, workflow::Review};
use ruphish_domain::campaign::{
    draft::{Configuration, Policy, Reference},
    working_hours::Definition,
};

#[derive(Clone, PartialEq, Eq)]
struct ReviewInputs {
    visible: bool,
    resources_loading: bool,
    retry: u64,
    generation: u64,
    policy_ready: bool,
    frozen: bool,
}

/// Automatic review lifecycle shared by the UI effect and functional scenarios.
#[derive(Default)]
pub struct ReviewFlow {
    previous: Option<ReviewInputs>,
}
impl ReviewFlow {
    /// Return an HTTP request snapshot only when review inputs/visit change.
    /// Finishing a request, displaying its error or editing the test recipient
    /// must not cause a request loop or discard an uncertain launch.
    pub fn update(
        &mut self,
        draft: &mut Draft,
        visible: bool,
        resources_loading: bool,
        retry: u64,
    ) -> Option<((u64, u64), Configuration)> {
        let inputs = ReviewInputs {
            visible,
            resources_loading,
            retry,
            generation: draft.generation,
            policy_ready: draft.policy_ready(),
            frozen: draft.launch.is_some(),
        };
        if self.previous.as_ref() == Some(&inputs) {
            return None;
        }
        self.previous = Some(inputs.clone());
        if inputs.frozen {
            return None;
        }
        if !visible || resources_loading || !inputs.policy_ready {
            draft.clear_review();
            return None;
        }
        draft.begin_review()
    }
}

/// The editable request and its last authoritative review.
#[derive(Clone, Default)]
pub struct Draft {
    /// Current form values.
    pub value: Configuration,
    /// Server-confirmed selection and schedule.
    pub review: Option<Review>,
    /// Request identity and draft generation currently being validated.
    pub review_request: Option<(u64, u64)>,
    /// Validation/network failure for the current review only.
    pub review_error: Option<String>,
    /// Distinguishes retries and repeated visits without changing the draft.
    pub review_sequence: u64,
    /// Edit generation, used to discard a stale review response.
    pub generation: u64,
    /// Stable key and exact body retained while a launch response is uncertain.
    pub launch: Option<(String, Create)>,
    /// Selected page request identity; late responses must not replace newer defaults.
    pub page_request: Option<(i64, u64)>,
}
impl Draft {
    /// Changing tracking must not turn unresolved page defaults into a confirmed redirect.
    pub fn set_track_opens(&mut self, enabled: bool) {
        self.edit(|v| {
            let unresolved = Policy {
                redirect_url: None,
                ..Policy::default()
            };
            v.policy.get_or_insert(unresolved).track_opens = enabled;
        });
    }
    /// Entered working hours, finished or not; none permits sending at any time.
    pub fn working_hours(&self) -> Option<Definition> {
        self.value.working_hours.clone()
    }
    /// Switch working hours on with starting values, or off.
    pub fn set_working_hours(&mut self, hours: Option<Definition>) {
        self.edit(|v| v.working_hours = hours);
    }
    /// Change entered working hours; an edit that arrives after switching off is dropped.
    pub fn edit_working_hours(&mut self, update: impl FnOnce(&mut Definition)) {
        if let Some(mut hours) = self.working_hours() {
            update(&mut hours);
            self.set_working_hours(Some(hours));
        }
    }
    /// Whether opened emails will be recorded; on until switched off.
    pub fn track_opens(&self) -> bool {
        self.value.policy.as_ref().is_none_or(|p| p.track_opens)
    }
    /// The learning page people see after submitting, zero while none is chosen; none when they
    /// follow a redirect instead.
    pub fn learning_page(&self) -> Option<i64> {
        self.value.policy.as_ref()?.learning_page_id
    }
    /// The redirect after submitting; none until the page's defaults are known.
    pub fn redirect(&self) -> Option<&str> {
        self.value.policy.as_ref()?.redirect_url.as_deref()
    }
    /// Change the redirect after submitting.
    pub fn set_redirect(&mut self, url: String) {
        self.edit(|v| v.policy.get_or_insert_default().redirect_url = Some(url));
    }
    /// Lead to a learning page, zero while none is chosen, or back to a redirect.
    pub fn set_learning_page(&mut self, id: Option<i64>) {
        let track_opens = self.track_opens();
        self.edit(|v| {
            v.policy = Some(Policy {
                track_opens,
                redirect_url: Some(String::new()),
                learning_page_id: id,
            });
        });
    }
    /// The command for this draft with the resources and policy a review confirmed.
    pub fn command(&self, review: &Review) -> Create {
        Create {
            learning_revision: review.learning_revision.clone(),
            selection: (&review.selection).into(),
            policy: Some(ruphish_contracts::campaign::Policy {
                track_opens: review.policy.track_opens,
                redirect_url: Some(review.policy.redirect_url.clone()),
                learning_page_id: review.policy.learning_page_id,
            }),
            ..self.value.clone().into()
        }
    }
    /// Select a page and replace the prior page's policy once its defaults arrive.
    pub fn select_page(&mut self, id: i64) -> Option<(i64, u64)> {
        if self.launch.is_some() {
            return None;
        }
        if self.learning_page().is_some() {
            self.edit(|v| v.selection.page = Reference { id });
            self.page_request = None;
            return None;
        }
        let track_opens = self.track_opens();
        self.edit(|v| {
            v.selection.page = Reference { id };
            v.policy = Some(Policy {
                track_opens,
                redirect_url: (id == 0).then(String::new),
                learning_page_id: None,
            });
        });
        self.page_request = (id != 0).then_some((id, self.generation));
        self.page_request
    }
    /// Apply only complete defaults from the currently requested page; failures block review.
    pub fn page_loaded(&mut self, request: (i64, u64), page: Option<(i64, &str)>) -> bool {
        if self.page_request != Some(request) || self.launch.is_some() {
            return false;
        }
        self.page_request = None;
        if let Some((_, redirect_url)) = page.filter(|(id, _)| *id == request.0) {
            self.set_redirect(redirect_url.to_owned());
        }
        true
    }
    /// The operator must see concrete policy values before requesting a review.
    pub fn policy_ready(&self) -> bool {
        self.page_request.is_none() && self.redirect().is_some()
    }
    /// Refuse edits while the outcome of a launch may be unknown.
    pub fn edit(&mut self, update: impl FnOnce(&mut Configuration)) {
        if self.launch.is_none() {
            update(&mut self.value);
            self.generation += 1;
            self.clear_review();
        }
    }
    /// Leaving review or changing inputs invalidates pending responses and old output.
    pub fn clear_review(&mut self) {
        if self.launch.is_none() {
            self.review = None;
            self.review_request = None;
            self.review_error = None;
        }
    }
    /// Start validation for the current visit; uncertain launches keep their frozen review.
    pub fn begin_review(&mut self) -> Option<((u64, u64), Configuration)> {
        if self.launch.is_some() {
            return None;
        }
        self.clear_review();
        self.review_sequence += 1;
        let request = (self.review_sequence, self.generation);
        self.review_request = Some(request);
        Some((request, self.value.clone()))
    }
    /// Only this visit's response can certify the unchanged draft or display an error.
    pub fn reviewed(&mut self, request: (u64, u64), result: Result<Review, String>) -> bool {
        if self.review_request != Some(request)
            || request.1 != self.generation
            || self.launch.is_some()
        {
            return false;
        }
        self.review_request = None;
        match result {
            Ok(review) => self.review = Some(review),
            Err(error) => self.review_error = Some(error),
        }
        true
    }
    /// Freeze reviewed revisions and reuse the same launch key/body on a retry.
    pub fn launch(&mut self, key: String) -> Option<(String, Create)> {
        if let Some(pending) = &self.launch {
            return Some(pending.clone());
        }
        let review = self.review.as_ref()?;
        self.launch = Some((key, self.command(review)));
        self.launch.clone()
    }
    /// A definite rejection requires a fresh review; a transport error must not call this.
    pub fn rejected(&mut self) {
        self.launch = None;
        self.clear_review();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::campaigns::working_hours::{set_day, starting_values};
    use ruphish_domain::campaign::working_hours::Day;
    use serde_json::{Value, json};
    fn configuration(value: Value) -> Configuration {
        serde_json::from_value(value).unwrap()
    }
    /// The reviewed launch as the server receives it.
    fn sent(launch: Option<(String, Create)>) -> (String, Value) {
        let (key, command) = launch.unwrap();
        (key, json!(command))
    }
    fn review(patch: Value) -> Review {
        fn merge(base: &mut Value, patch: Value) {
            if let (Some(base), Some(fields)) = (base.as_object_mut(), patch.as_object()) {
                for (key, value) in fields {
                    merge(base.entry(key).or_insert(Value::Null), value.clone());
                }
            } else {
                *base = patch;
            }
        }
        let mut value = json!({"total":1,"duplicate_count":0,"launch_date":123,"send_by_date":null,"complete_by_date":null,
            "selection":{"groups":[],"template":{"id":1,"name":"Template","revision":"v1"},"page":{"id":2,"name":"Page","revision":"v1"},"smtp":{"id":3,"name":"SMTP","revision":"v1"}},
            "policy":{"track_opens":true,"redirect_url":""},"working_hours":null,"first_eligible_date":null,"reporting_mode":"identified","mailer_enabled":true,"conflict_count":0,"conflicts":[],
            "preview":{"subject":"Subject","html":"<p>Preview</p>","text":"Preview","visible_sender":"Sender","transport_sender":"Sender"}});
        merge(&mut value, patch);
        serde_json::from_value(value).unwrap()
    }
    fn campaign_draft() -> Draft {
        Draft {
            value: configuration(
                json!({"name":"Training","policy":{"track_opens":true,"redirect_url":""}}),
            ),
            ..Default::default()
        }
    }
    #[test]
    fn reviewed_launch_uses_command_references_and_retains_retry_identity() {
        let mut draft = Draft {
            value: configuration(
                json!({"name":"Training","url":"https://example.test","selection":{"groups":[],"template":{"id":1},"page":{"id":2},"smtp":{"id":3}}}),
            ),
            ..Default::default()
        };
        let (ticket, _) = draft.begin_review().unwrap();
        assert!(draft.reviewed(
            ticket,
            Ok(review(
                json!({"selection":{"groups":[{"id":8,"name":"Audience","revision":"r8"}]}})
            ))
        ));
        let first = sent(draft.launch("one-operation".into()));
        let selection = &first.1["selection"];
        assert_eq!(selection["groups"], json!([{"id":8,"revision":"r8"}]));
        assert_eq!(selection["template"]["revision"], "v1");
        assert!(first.1["selection"]["template"].get("name").is_none());
        assert_eq!(sent(draft.launch("another-key".into())), first);
    }
    #[test]
    fn learning_destination_survives_landing_selection_review_and_uncertain_launch_retry() {
        let mut draft = Draft {
            value: configuration(
                json!({"selection":{"page":{"id":1}},"policy":{"track_opens":true,"redirect_url":"","learning_page_id":42}}),
            ),
            ..Default::default()
        };
        assert!(draft.select_page(2).is_none());
        assert_eq!(draft.learning_page(), Some(42));
        let (request, _) = draft.begin_review().unwrap();
        assert!(draft.reviewed(
            request,
            Ok(review(
                json!({"policy":{"track_opens":true,"learning_page_id":42},"learning_revision":"reviewed-learning-v1"})
            ))
        ));
        let first = sent(draft.launch("learning-launch".into()));
        assert_eq!(first.1["policy"]["learning_page_id"], 42);
        assert_eq!(first.1["learning_revision"], "reviewed-learning-v1");
        draft.set_learning_page(Some(99));
        assert_eq!(sent(draft.launch("different-key".into())), first);
    }
    #[test]
    fn automatic_review_waits_for_resources_and_defaults_then_revalidates_each_visit() {
        let mut flow = ReviewFlow::default();
        let mut d = campaign_draft();
        assert!(flow.update(&mut d, false, false, 0).is_none());
        assert!(flow.update(&mut d, true, true, 0).is_none());
        let page = d.select_page(7).unwrap();
        assert!(flow.update(&mut d, true, false, 0).is_none());
        assert!(d.launch("premature".into()).is_none());
        d.page_loaded(page, Some((7, "")));
        let (first, sent) = flow.update(&mut d, true, false, 0).unwrap();
        assert_eq!(sent.selection.page.id, 7);
        assert!(flow.update(&mut d, true, false, 0).is_none());
        d.reviewed(first, Ok(review(json!({"total":1}))));
        assert!(flow.update(&mut d, true, false, 0).is_none());
        assert_eq!(d.review.as_ref().unwrap().total, 1);
        assert!(flow.update(&mut d, false, false, 0).is_none());
        assert!(d.review.is_none());
        let (revisited, body) = flow.update(&mut d, true, false, 0).unwrap();
        assert_eq!(body, sent);
        assert_ne!(revisited, first);
        d.edit(|v| v.name = String::from("Edited training"));
        let (edited, body) = flow.update(&mut d, true, false, 0).unwrap();
        assert_eq!(body.name, "Edited training");
        assert!(!d.reviewed(revisited, Ok(review(json!({"total":100})))));
        assert!(!d.reviewed(revisited, Err("Old network error".into())));
        assert_eq!(d.review_request, Some(edited));
    }
    #[test]
    fn automatic_review_failure_waits_for_retry_or_edits_and_refresh_revokes_old_validation() {
        let mut flow = ReviewFlow::default();
        let mut d = campaign_draft();
        let (invalid, _) = flow.update(&mut d, true, false, 0).unwrap();
        d.reviewed(invalid, Err("Missing recipient group".into()));
        assert!(flow.update(&mut d, true, false, 0).is_none());
        assert!(d.launch("invalid".into()).is_none());
        let (retry, _) = flow.update(&mut d, true, false, 1).unwrap();
        assert!(d.review_error.is_none());
        d.reviewed(retry, Err("Network request failed".into()));
        assert!(flow.update(&mut d, true, false, 1).is_none());
        d.edit(|v| v.selection.groups = vec![Reference { id: 3 }]);
        let (corrected, body) = flow.update(&mut d, true, false, 1).unwrap();
        assert_eq!(body.selection.groups, [Reference { id: 3 }]);
        d.reviewed(corrected, Ok(review(json!({"total":2}))));
        assert!(flow.update(&mut d, true, false, 1).is_none());
        assert!(flow.update(&mut d, true, true, 1).is_none());
        assert!(d.review.is_none());
        assert!(d.launch("refreshing".into()).is_none());
        let (refreshed, _) = flow.update(&mut d, true, false, 1).unwrap();
        assert!(!d.reviewed(corrected, Err("Late failure".into())));
        d.reviewed(refreshed, Ok(review(json!({"total":3}))));
        assert_eq!(d.review.as_ref().unwrap().total, 3);
    }
    #[test]
    fn automatic_review_never_replaces_an_uncertain_launch_but_revalidates_a_definite_rejection() {
        let mut flow = ReviewFlow::default();
        let mut d = campaign_draft();
        let (request, _) = flow.update(&mut d, true, false, 0).unwrap();
        d.reviewed(request, Ok(review(json!({"selection":{"template":{"id":7,"revision":"v1"}},"policy":{"track_opens":true,"redirect_url":""}}))));
        let original = sent(d.launch("original".into()));
        assert!(flow.update(&mut d, true, false, 0).is_none());
        assert!(flow.update(&mut d, true, true, 1).is_none());
        assert!(flow.update(&mut d, true, false, 1).is_none());
        assert_eq!(sent(d.launch("different".into())), original);
        d.rejected();
        let (fresh, _) = flow.update(&mut d, true, false, 2).unwrap();
        assert!(d.launch("not-ready".into()).is_none());
        assert!(!d.reviewed(request, Ok(review(json!({"total":999})))));
        d.reviewed(fresh, Ok(review(json!({"selection":{"template":{"id":7,"revision":"v2"}},"policy":{"track_opens":true,"redirect_url":""}}))));
        let (key, body) = sent(d.launch("new-attempt".into()));
        assert_eq!(key, "new-attempt");
        assert_eq!(body["selection"]["template"]["revision"], "v2");
    }
    #[test]
    fn selected_defaults_are_visible_editable_and_explicit_in_the_launch() {
        let mut d = Draft {
            value: configuration(json!({})),
            ..Default::default()
        };
        let request = d.select_page(12).unwrap();
        assert!(!d.policy_ready());
        assert!(d.page_loaded(request, Some((12, "https://training.example.test/finish"))));
        assert_eq!(
            json!(d.value.policy),
            json!({"track_opens":true,"redirect_url":"https://training.example.test/finish"})
        );
        assert!(d.policy_ready());
        d.set_redirect(String::new());
        let explicit = json!({"track_opens":true,"redirect_url":""});
        assert_eq!(json!(d.value.policy), explicit);
        let (request, _) = d.begin_review().unwrap();
        assert!(d.reviewed(
            request,
            Ok(review(
                json!({"selection":{"page":{"id":12,"revision":"reviewed"}},"policy":explicit})
            ))
        ));
        let (_, body) = sent(d.launch("stable-key".into()));
        assert_eq!(
            body["policy"],
            json!({"track_opens":true,"redirect_url":""})
        );
        assert!(d.select_page(13).is_none());
        assert_eq!(sent(d.launch("different-key".into())).1, body);
    }
    #[test]
    fn page_changes_discard_stale_defaults_and_failures_without_losing_other_edits() {
        let mut d = Draft {
            value: configuration(json!({})),
            ..Default::default()
        };
        let old = d.select_page(1).unwrap();
        let current = d.select_page(2).unwrap();
        d.edit(|v| v.name = String::from("Keep this campaign name"));
        assert!(!d.page_loaded(old, None));
        assert_eq!(d.page_request, Some(current));
        assert!(!d.page_loaded(old, Some((1, "old"))));
        assert!(d.page_loaded(current, Some((2, ""))));
        assert_eq!(d.value.name, "Keep this campaign name");
        assert_eq!(
            json!(d.value.policy),
            json!({"track_opens":true,"redirect_url":""})
        );
        let retry = d.select_page(2).unwrap();
        assert!(!d.page_loaded(current, None));
        assert!(d.page_loaded(retry, None));
        assert!(!d.policy_ready());
        for response in [None, Some((3, "wrong page"))] {
            let retry = d.select_page(2).unwrap();
            assert!(d.page_loaded(retry, response));
            assert!(!d.policy_ready());
        }
        let retry = d.select_page(2).unwrap();
        assert!(d.select_page(0).is_none());
        assert!(!d.page_loaded(retry, Some((2, "late"))));
        assert!(d.policy_ready());
        assert_eq!(
            json!(d.value.policy),
            json!({"track_opens":true,"redirect_url":""})
        );
    }
    #[test]
    fn editing_invalidates_review_and_discards_a_late_response() {
        let mut d = Draft {
            value: configuration(json!({"name":"Original"})),
            ..Default::default()
        };
        let (old, original) = d.begin_review().unwrap();
        assert_eq!(original.name, "Original");
        d.edit(|v| v.name = String::from("Edited"));
        let (current, edited) = d.begin_review().unwrap();
        assert_eq!(edited.name, "Edited");
        assert!(!d.reviewed(old, Ok(review(json!({"total":500})))));
        assert!(!d.reviewed(old, Err("Stale validation failure".into())));
        assert_eq!(d.review_request, Some(current));
        assert!(d.reviewed(current, Ok(review(json!({"total":2})))));
        d.edit(|v| v.name = String::from("New"));
        assert!(d.review.is_none());
    }
    #[test]
    fn returning_to_review_revalidates_unchanged_drafts_and_retry_clears_failure() {
        let mut d = Draft {
            value: configuration(json!({"name":"Keep this draft"})),
            ..Default::default()
        };
        let (first, body) = d.begin_review().unwrap();
        assert!(d.launch("not-validated".into()).is_none());
        d.clear_review(); // Back while the request is in flight.
        let (second, same_body) = d.begin_review().unwrap();
        assert_eq!(same_body, body);
        assert!(!d.reviewed(first, Ok(review(json!({"total":100})))));
        assert!(!d.reviewed(first, Err("Old request failed".into())));
        assert!(d.reviewed(second, Err("Template was removed".into())));
        assert!(d.review.is_none());
        assert!(d.review_request.is_none());
        assert_eq!(d.review_error.as_deref(), Some("Template was removed"));
        assert!(d.launch("still-invalid".into()).is_none());
        let (retry, _) = d.begin_review().unwrap();
        assert!(d.review_error.is_none());
        assert!(!d.reviewed(second, Ok(review(json!({"total":100})))));
        assert!(d.reviewed(retry, Ok(review(json!({"total":2})))));
        assert_eq!(d.review.as_ref().unwrap().total, 2);
        d.clear_review(); // Returning again must not use the old server result.
        assert!(d.review.is_none());
        let (revisited, _) = d.begin_review().unwrap();
        assert_ne!(revisited, retry);
        assert_eq!(d.value, body);
    }
    #[test]
    fn lost_launch_response_retains_body_key_and_reviewed_resource_versions() {
        let mut d = Draft {
            value: configuration(json!({"name":"Reviewed"})),
            ..Default::default()
        };
        let (request, _) = d.begin_review().unwrap();
        d.reviewed(request,Ok(review(json!({"selection":{"template":{"id":7,"revision":"v1"}},"policy":{"track_opens":true,"redirect_url":""}}))));
        let first = sent(d.launch("first-key".into()));
        assert!(d.begin_review().is_none());
        d.clear_review();
        assert!(d.review.is_some());
        d.edit(|v| v.name = String::from("Must not replace an uncertain launch"));
        assert_eq!(sent(d.launch("new-key".into())), first);
        assert_eq!(d.value.name, "Reviewed");
        d.rejected();
        assert!(d.launch("retry".into()).is_none());
    }
    /// Every other step is complete, so only the schedule can be reported.
    fn ready_draft() -> Configuration {
        configuration(
            json!({"name":"Training","url":"https://example.test","selection":{"groups":[{"id":1}],"template":{"id":1},"page":{"id":2},"smtp":{"id":3}},"policy":{"track_opens":true,"redirect_url":""}}),
        )
    }
    fn schedule_errors(value: &Configuration) -> Vec<String> {
        value
            .readiness(2, 0)
            .issues()
            .iter()
            .map(|issue| {
                assert_eq!(ruphish_domain::campaign::draft::field_step(&issue.field), 2);
                issue.field.clone()
            })
            .collect()
    }
    #[test]
    fn unfinished_working_hours_survive_a_save_but_block_review_until_corrected_or_switched_off() {
        let mut d = Draft {
            value: ready_draft(),
            ..Default::default()
        };
        assert_eq!(d.working_hours(), None);
        d.set_working_hours(Some(starting_values("Europe/Berlin".into())));
        assert!(schedule_errors(&d.value).is_empty());
        d.edit_working_hours(|hours| {
            for day in Day::ALL {
                set_day(hours, day, false);
            }
        });
        assert_eq!(schedule_errors(&d.value), ["working_hours.weekdays"]);
        d.edit_working_hours(|hours| hours.opens.clear());

        assert!(
            d.value.validate(),
            "unfinished hours are a valid saved draft"
        );
        let mut reopened = Draft {
            value: configuration(json!(d.value)),
            ..Default::default()
        };
        assert_eq!(reopened.working_hours(), d.working_hours());
        assert_eq!(schedule_errors(&reopened.value), ["working_hours.opens"]);

        let mut corrected = reopened.clone();
        corrected.edit_working_hours(|hours| {
            hours.opens = "22:00".into();
            set_day(hours, Day::Sunday, true);
            set_day(hours, Day::Tuesday, true);
        });
        assert!(schedule_errors(&corrected.value).is_empty());
        assert_eq!(
            json!(corrected.value.working_hours),
            json!({"weekdays":["tuesday","sunday"],"opens":"22:00","closes":"17:00","time_zone":"Europe/Berlin"})
        );

        reopened.set_working_hours(None);
        reopened.edit_working_hours(|hours| hours.opens = "10:00".into());
        assert!(reopened.value.working_hours.is_none());
        assert!(schedule_errors(&reopened.value).is_empty());
    }
    #[test]
    fn late_reviews_never_replace_newer_working_hours_and_uncertain_launches_freeze_them() {
        let mut d = Draft {
            value: ready_draft(),
            ..Default::default()
        };
        d.set_working_hours(Some(starting_values("UTC".into())));
        let older = json!(d.working_hours());
        let (late, _) = d.begin_review().unwrap();
        d.edit_working_hours(|hours| hours.closes = "12:00".into());
        let hours = json!(d.working_hours());
        assert!(!d.reviewed(
            late,
            Ok(review(
                json!({"working_hours":older,"first_eligible_date":123})
            ))
        ));
        assert!(d.review.is_none());

        let (current, body) = d.begin_review().unwrap();
        assert_eq!(json!(body.working_hours), hours);
        assert!(d.reviewed(
            current,
            Ok(review(
                json!({"working_hours":hours,"first_eligible_date":123})
            ))
        ));
        let pending = sent(d.launch("one-operation".into()));
        assert_eq!(pending.1["working_hours"], hours);
        d.set_working_hours(None);
        d.edit_working_hours(|hours| hours.closes = "13:00".into());
        assert_eq!(json!(d.working_hours()), hours);
        assert_eq!(sent(d.launch("another".into())), pending);
        d.rejected();
        assert_eq!(json!(d.working_hours()), hours);
    }
    #[test]
    fn changing_page_defaults_preserves_disabled_open_tracking() {
        let mut draft = Draft {
            value: configuration(json!({"policy":null,"selection":{"page":{"id":1}}})),
            ..Default::default()
        };
        draft.set_track_opens(false);
        assert_eq!(
            json!(draft.value.policy),
            json!({"track_opens":false,"redirect_url":null})
        );
        assert!(!draft.policy_ready());
        let request = draft.select_page(2).unwrap();
        assert!(!draft.track_opens());
        assert!(draft.page_loaded(request, Some((2, "https://example.test/finish"))));
        assert!(!draft.track_opens());
        assert_eq!(draft.redirect(), Some("https://example.test/finish"));
        draft.select_page(0);
        assert!(!draft.track_opens());
        let request = draft.select_page(3).unwrap();
        assert!(draft.page_loaded(request, None));
        assert!(!draft.policy_ready());
        let saved = draft.value.clone();
        assert!(
            saved.validate(),
            "failed page defaults must remain saveable"
        );
        let policy = saved.policy.unwrap();
        assert!(!policy.track_opens);
        assert!(policy.redirect_url.is_none());
    }
}

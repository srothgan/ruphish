//! The saved resources a campaign can select, as the editor and the draft page read them.
use crate::resources::inventory::SummaryRow;
use ruphish_contracts::domains::Domain;
use ruphish_domain::campaign::draft::Configuration;

/// Every selectable resource by its role in a campaign.
#[derive(Clone, Default)]
pub struct Choices {
    /// Recipient groups.
    pub groups: Vec<SummaryRow>,
    /// Email templates.
    pub templates: Vec<SummaryRow>,
    /// Landing pages.
    pub pages: Vec<SummaryRow>,
    /// Learning pages.
    pub learning_pages: Vec<SummaryRow>,
    /// Sending profiles.
    pub profiles: Vec<SummaryRow>,
    /// Domains that may host a campaign; empty where they are not requested.
    pub domains: Vec<Domain>,
}
/// The current name of a resource, unless it was deleted.
pub fn name(rows: &[SummaryRow], id: i64) -> Option<&str> {
    rows.iter()
        .find(|row| row.id == id)
        .map(|row| row.name.as_str())
}
impl Choices {
    /// Whether the draft selects a group, template, page or profile that no longer exists.
    pub fn missing(&self, draft: &Configuration) -> bool {
        let selection = &draft.selection;
        let gone = |rows: &[SummaryRow], id| id > 0 && name(rows, id).is_none();
        gone(&self.templates, selection.template.id)
            || gone(&self.pages, selection.page.id)
            || gone(&self.profiles, selection.smtp.id)
            || selection
                .groups
                .iter()
                .any(|group| gone(&self.groups, group.id))
    }
}

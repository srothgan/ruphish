//! Observed evidence of each participant, condensed for the domain's progression rules.

macro_rules! repository {
    () => {
        use provider::dialect;
        /// At most 64 evidence groups, regardless of campaign size or repeated events.
        pub(super) const GROUPS: &str = "SELECT accepted,opened,clicked,submitted,reported,credentials,count(*) AS recipients FROM outcomes GROUP BY accepted,opened,clicked,submitted,reported,credentials";

        pub(super) fn summarize(
            rows: Vec<dialect::Row>,
        ) -> Result<ruphish_domain::reporting::Progression, sqlx::Error> {
            use sqlx::Row;
            let mut summary = ruphish_domain::reporting::Progression::default();
            for row in rows {
                summary.include(
                    ruphish_domain::reporting::Observations {
                        accepted: row.try_get("accepted")?,
                        opened: row.try_get("opened")?,
                        clicked: row.try_get("clicked")?,
                        submitted: row.try_get("submitted")?,
                        reported: row.try_get("reported")?,
                        credentials: row.try_get("credentials")?,
                    },
                    row.try_get("recipients")?,
                );
            }
            Ok(summary)
        }
    };
}
pub(crate) use repository;

//! Spreadsheet output from an authorized, immutable analysis snapshot.
use crate::resources::protect_formula;
use ruphish_application::{reporting::*, resources::Error};

/// UTC seconds as a cell; Go zero time and unrepresentable values stay blank.
fn date(seconds: Option<i64>) -> String {
    use ruphish_application::datetime;
    seconds
        .and_then(|seconds| datetime::from_seconds(seconds).ok())
        .filter(|value| *value != datetime::ZERO_TIMESTAMP)
        .map(datetime::utc)
        .unwrap_or_default()
}

/// One worksheet, or the whole of a CSV file.
struct Table {
    name: &'static str,
    rows: Vec<Vec<String>>,
    /// Which cells, by row and column, hold numbers; every other cell is text.
    numeric: fn(usize, usize) -> bool,
}
impl Table {
    fn new(
        name: &'static str,
        header: &[&str],
        rows: impl Iterator<Item = Vec<String>>,
        numeric: fn(usize, usize) -> bool,
    ) -> Self {
        let header = header.iter().map(|&column| column.to_owned()).collect();
        Self {
            name,
            rows: std::iter::once(header).chain(rows).collect(),
            numeric,
        }
    }
}

/// A participant's label and reference cells, blank for campaign-wide events.
fn identity(participant: Option<&ParticipantView>) -> [String; 2] {
    [
        participant.map(|p| p.label.clone()).unwrap_or_default(),
        participant
            .and_then(|p| p.reference.as_ref())
            .map(|reference| reference.as_str().to_owned())
            .unwrap_or_default(),
    ]
}

fn participants(a: &Analysis) -> Table {
    Table::new(
        "Participants",
        &[
            "Participant",
            "Participant reference",
            "Name",
            "Position",
            "Delivery",
            "Accepted events",
            "Open events",
            "Click events",
            "Submission events",
            "Report events",
            "Send Date (UTC)",
            "Modified Date (UTC)",
        ],
        a.participants.iter().map(|r| {
            let mut cells = identity(Some(&r.participant)).to_vec();
            cells.extend([
                r.participant.name.clone(),
                r.position.clone(),
                r.delivery.as_str().to_owned(),
            ]);
            cells.extend(r.counts.iter().enumerate().map(|(i, count)| {
                if i == 1 && !a.track_opens {
                    "Not tracked".into()
                } else {
                    count.to_string()
                }
            }));
            cells.extend([date(Some(r.send_date)), date(r.modified_date)]);
            cells
        }),
        |row, column| row > 0 && (5..=9).contains(&column),
    )
}

fn events(a: &Analysis) -> Table {
    Table::new(
        "Events",
        &[
            "Event ID",
            "Participant",
            "Participant reference",
            "Time (UTC)",
            "Event",
            "Source",
            "Password present",
            "Edited",
            "Browser",
            "Operating system",
            "Device",
        ],
        a.events.iter().map(|e| {
            let mut cells = vec![e.id.to_string()];
            cells.extend(identity(e.participant.as_ref()));
            cells.extend([
                e.time.clone(),
                e.kind.label().into(),
                e.source.as_str().into(),
                e.password_present
                    .map(|v| v.to_string())
                    .unwrap_or_default(),
                e.edited.to_string(),
                e.client.map(|c| c.browser.key()).unwrap_or_default().into(),
                e.client.map(|c| c.os.key()).unwrap_or_default().into(),
                e.client.map(|c| c.device.key()).unwrap_or_default().into(),
            ]);
            cells
        }),
        |row, column| row > 0 && column == 0,
    )
}

/// The snapshot's selection and totals.
fn summary(a: &Analysis, f: &Filter) -> Table {
    let selection: Vec<_> = f
        .participants
        .iter()
        .map(ParticipantReference::as_str)
        .collect();
    let mut summary = vec![
        vec!["Campaign".into(), a.name.clone()],
        vec!["Campaign ID".into(), a.id.to_string()],
        vec!["Snapshot (UTC Unix seconds)".into(), a.as_of.to_string()],
        vec!["Audience".into(), a.audience.to_string()],
        vec![
            "From (inclusive UTC seconds)".into(),
            f.from.map(|v| v.to_string()).unwrap_or_default(),
        ],
        vec![
            "Until (exclusive UTC seconds)".into(),
            f.until.map(|v| v.to_string()).unwrap_or_default(),
        ],
        vec!["Participant search".into(), f.search.clone()],
        vec![
            "Selected participant references".into(),
            selection.join(","),
        ],
        vec![
            "Event filter".into(),
            f.event
                .iter()
                .map(|kind| kind.label())
                .collect::<Vec<_>>()
                .join(", "),
        ],
        vec![
            "Source filter".into(),
            f.source
                .map(ruphish_domain::reporting::Source::as_str)
                .unwrap_or_default()
                .into(),
        ],
    ];
    for (index, name) in ["Accepted", "Opened", "Clicked", "Submitted", "Reported"]
        .iter()
        .enumerate()
    {
        summary.push(vec![
            format!("{name} unique participants"),
            if index == 1 && !a.track_opens {
                "Not tracked".into()
            } else {
                a.unique[index].to_string()
            },
        ]);
        summary.push(vec![
            format!("{name} total events"),
            if index == 1 && !a.track_opens {
                "Not tracked".into()
            } else {
                a.totals[index].to_string()
            },
        ]);
    }
    summary.push(vec![
        "Filtered event rows".into(),
        a.event_total.to_string(),
    ]);
    summary.push(vec![
        "Filtered participant rows".into(),
        a.recipient_total.to_string(),
    ]);
    Table {
        name: "Summary",
        rows: summary,
        numeric: |row, column| column == 1 && (matches!(row, 1..=5) || row >= 9),
    }
}

pub(crate) fn generate(
    a: Analysis,
    f: &Filter,
    format: &str,
    scope: &str,
) -> Result<Download, Error> {
    let mut tables = Vec::new();
    if scope != "events" {
        tables.push(participants(&a));
    }
    if scope != "recipients" {
        tables.push(events(&a));
    }
    if format == "csv" {
        // The caller admits one table per CSV file.
        let mut writer = csv::Writer::from_writer(Vec::new());
        for row in tables.iter().flat_map(|table| &table.rows) {
            writer
                .write_record(row.iter().map(|s| protect_formula(s)))
                .map_err(|_| Error::Internal)?;
        }
        let bytes = writer.into_inner().map_err(|_| Error::Internal)?;
        return Ok(Download {
            content_type: "text/csv; charset=utf-8",
            extension: "csv",
            bytes,
        });
    }
    let mut book = rust_xlsxwriter::Workbook::new();
    for table in std::iter::once(summary(&a, f)).chain(tables) {
        let sheet = book
            .add_worksheet_with_constant_memory()
            .map_err(|_| Error::Internal)?;
        sheet.set_name(table.name).map_err(|_| Error::Internal)?;
        sheet.set_freeze_panes(1, 0).map_err(|_| Error::Internal)?;
        for (i, row) in table.rows.iter().enumerate() {
            for (j, text) in row.iter().enumerate() {
                if (table.numeric)(i, j)
                    && let Ok(number) = text.parse::<f64>()
                {
                    sheet
                        .write_number(i as u32, j as u16, number)
                        .map_err(|_| Error::Internal)?;
                } else {
                    // Explicit string cells never become spreadsheet formulas.
                    sheet
                        .write_string(i as u32, j as u16, text)
                        .map_err(|_| Error::Invalid("export_cell_too_large".into()))?;
                }
            }
        }
    }
    let bytes = book.save_to_buffer().map_err(|_| Error::Internal)?;
    Ok(Download {
        content_type: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        extension: "xlsx",
        bytes,
    })
}

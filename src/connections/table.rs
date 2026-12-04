use tui_input::Input;

use super::{Connection, Rate};

/// One row of the connections table.
#[derive(Debug, Clone)]
pub struct ConnectionRow {
    pub connection: Connection,
    /// What it moved since the frame before; `None` when it was not in that
    /// frame, so there is nothing to measure against.
    pub rate: Option<Rate>,
    /// It appeared within the last three frames.
    pub fresh: bool,
}

impl ConnectionRow {
    /// The name the table shows: the host, else the address it went to;
    /// empty when the kernel gave neither.
    #[must_use]
    pub fn host(&self) -> &str {
        let metadata = &self.connection.metadata;
        if metadata.host.is_empty() {
            &metadata.destination_ip
        } else {
            &metadata.host
        }
    }

    /// Whether any field the filter looks at contains `needle`, which is
    /// lowercase already.
    #[must_use]
    pub fn matches(connection: &Connection, needle: &str) -> bool {
        if needle.is_empty() {
            return true;
        }
        let metadata = &connection.metadata;
        [
            &metadata.host,
            &metadata.destination_ip,
            &metadata.process,
            &connection.rule,
            &connection.rule_payload,
        ]
        .into_iter()
        .chain(&connection.chains)
        .any(|field| field.to_lowercase().contains(needle))
    }
}

/// The ordered connections and the filter applied to them.
#[derive(Debug, Default)]
pub struct ConnectionTable {
    rows: Option<Vec<ConnectionRow>>,
    filter: Input,
}

impl ConnectionTable {
    /// The ordered rows, or `None` until the stream supplies a frame.
    #[must_use]
    pub fn rows(&self) -> Option<&[ConnectionRow]> {
        self.rows.as_deref()
    }

    #[must_use]
    pub fn filter(&self) -> &Input {
        &self.filter
    }

    pub fn set_rows(&mut self, rows: Option<Vec<ConnectionRow>>) {
        self.rows = rows;
    }

    pub fn edit_rows(&mut self, edit: impl FnOnce(&mut Vec<ConnectionRow>)) {
        if let Some(rows) = &mut self.rows {
            edit(rows);
        }
    }

    pub fn edit_filter(&mut self, edit: impl FnOnce(&mut Input)) {
        edit(&mut self.filter);
    }

    /// The rows that pass the filter, in table order.
    #[must_use]
    pub fn visible(&self) -> Vec<&ConnectionRow> {
        let Some(rows) = &self.rows else {
            return vec![];
        };
        let needle = self.filter.value().to_lowercase();
        rows.iter()
            .filter(|row| ConnectionRow::matches(&row.connection, &needle))
            .collect()
    }

    #[must_use]
    pub fn selected(&self, cursor: usize) -> Option<&ConnectionRow> {
        let visible = self.visible();
        let last = visible.len().checked_sub(1)?;
        visible.get(cursor.min(last)).copied()
    }
}

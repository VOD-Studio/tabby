use std::ops::Index;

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
    fn matches(connection: &Connection, needle: &str, folded: &mut String) -> bool {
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
        .any(|field| {
            if !field.is_ascii() {
                return field.to_lowercase().contains(needle);
            }
            if field.len() < needle.len() {
                return false;
            }
            folded.clear();
            folded.push_str(field);
            folded.make_ascii_lowercase();
            folded.contains(needle)
        })
    }
}

/// The rows that pass the filter, in table order.
#[derive(Debug, Clone, Copy)]
pub struct VisibleConnections<'a> {
    rows: &'a [ConnectionRow],
    matches: Option<&'a [usize]>,
}

impl<'a> VisibleConnections<'a> {
    #[must_use]
    pub fn len(self) -> usize {
        self.matches.map_or(self.rows.len(), <[usize]>::len)
    }

    #[must_use]
    pub fn is_empty(self) -> bool {
        self.len() == 0
    }

    #[must_use]
    pub fn get(self, index: usize) -> Option<&'a ConnectionRow> {
        let index = match self.matches {
            Some(matches) => *matches.get(index)?,
            None => index,
        };
        self.rows.get(index)
    }

    pub fn iter(self) -> impl Iterator<Item = &'a ConnectionRow> {
        let (all, matches) = self
            .matches
            .map_or((self.rows, &[][..]), |matches| (&[][..], matches));
        all.iter()
            .chain(matches.iter().map(move |&index| &self.rows[index]))
    }
}

impl Index<usize> for VisibleConnections<'_> {
    type Output = ConnectionRow;

    fn index(&self, index: usize) -> &Self::Output {
        self.get(index)
            .expect("visible connection index out of bounds")
    }
}

/// The ordered connections and the filter applied to them.
#[derive(Debug, Default)]
pub struct ConnectionTable {
    rows: Option<Vec<ConnectionRow>>,
    filter: Input,
    needle: String,
    matches: Vec<usize>,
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
        self.reindex();
    }

    pub fn edit_rows(&mut self, edit: impl FnOnce(&mut Vec<ConnectionRow>)) {
        if let Some(rows) = &mut self.rows {
            edit(rows);
            self.reindex();
        }
    }

    pub fn edit_filter(&mut self, edit: impl FnOnce(&mut Input)) {
        edit(&mut self.filter);
        let needle = self.filter.value().to_lowercase();
        if needle != self.needle {
            self.needle = needle;
            self.reindex();
        }
    }

    fn reindex(&mut self) {
        self.matches.clear();
        if let Some(rows) = &self.rows
            && !self.needle.is_empty()
        {
            // The same buffer serves every ASCII field across the whole table.
            let mut folded = String::new();
            self.matches
                .extend(rows.iter().enumerate().filter_map(|(index, row)| {
                    ConnectionRow::matches(&row.connection, &self.needle, &mut folded)
                        .then_some(index)
                }));
        }
    }

    /// Whether a connection in a newly received frame passes the table's filter.
    #[must_use]
    pub fn matches(&self, connection: &Connection) -> bool {
        ConnectionRow::matches(connection, &self.needle, &mut String::new())
    }

    /// The rows that pass the filter, in table order.
    #[must_use]
    pub fn visible(&self) -> VisibleConnections<'_> {
        VisibleConnections {
            rows: self.rows().unwrap_or_default(),
            matches: (!self.needle.is_empty()).then_some(&self.matches),
        }
    }

    #[must_use]
    pub fn selected(&self, cursor: usize) -> Option<&ConnectionRow> {
        let visible = self.visible();
        let last = visible.len().checked_sub(1)?;
        visible.get(cursor.min(last))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filter_matches_case_within_each_field_including_unicode_expansion() {
        let mut table = ConnectionTable::default();
        table.set_rows(Some(vec![ConnectionRow {
            connection: Connection {
                rule: "PREFIX".to_owned(),
                rule_payload: "POSTFIX".to_owned(),
                chains: vec![
                    "A very LONG Route".to_owned(),
                    "ΟΣ".to_owned(),
                    "İ".to_owned(),
                ],
                ..Connection::default()
            },
            rate: None,
            fresh: false,
        }]));

        for (needle, matches) in [
            ("long ROUTE", true),
            ("ος", true),
            ("οσ", false),
            ("i\u{307}", true),
            ("fixpost", false),
        ] {
            table.edit_filter(|filter| *filter = Input::new(needle.to_owned()));
            assert_eq!(table.selected(0).is_some(), matches, "{needle}");
        }
    }
}

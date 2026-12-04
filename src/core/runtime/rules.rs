use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fmt::Write as _,
};

use saphyr_parser::{Event, Marker, Parser, ScalarStyle, ScanError, Span};

use super::Unsupported;

/// Prepends rules at the sequence's opening, preserving its entries, comments
/// and formatting. A flow sequence stays in flow style. An alias gets its own
/// sequence so the anchor it references is left alone.
pub(super) fn prepend<'a>(text: &'a str, rules: &[String]) -> Result<Cow<'a, str>, Unsupported> {
    if rules.is_empty() {
        return Ok(Cow::Borrowed(text));
    }
    let mut events = Parser::new_from_str(text);
    let mut depth = 0;
    let mut key = true;
    let mut root = None;
    let mut has_merge = false;
    while let Some(event) = events.next() {
        let (event, span) = event.map_err(|_| Unsupported)?;
        if depth == 1 && key {
            if event == Event::MappingEnd {
                break;
            }
            if matches!(event, Event::Scalar(ref name, ..) if name == "rules") {
                return insert(text, rules, span.end, &mut events).map(Cow::Owned);
            }
            has_merge |= is_merge(&event);
        }
        match event {
            Event::MappingStart(..) if depth == 0 => {
                root = Some(span.start);
                depth = 1;
            }
            Event::MappingStart(..) | Event::SequenceStart(..) => depth += 1,
            Event::MappingEnd | Event::SequenceEnd => {
                depth -= 1;
                if depth == 1 {
                    key = !key;
                }
            }
            Event::Alias(_) | Event::Scalar(..) if depth == 1 => key = !key,
            _ => {}
        }
    }

    let root = root.ok_or(Unsupported)?;
    let at = offset(text, root)?;
    let newline = newline(text);
    let indent = " ".repeat(root.col());
    let base = if has_merge {
        References::read(text)?.inherited_rules()?
    } else {
        vec![]
    };
    Ok(replace(
        text,
        at..at,
        &format!("rules: {}{newline}{indent}", flow(rules, &base)),
    )
    .into())
}

fn insert<'a>(
    text: &'a str,
    rules: &[String],
    key_end: Marker,
    events: &mut impl Iterator<Item = Result<(Event<'a>, Span), ScanError>>,
) -> Result<String, Unsupported> {
    let (value, span) = events.next().ok_or(Unsupported)?.map_err(|_| Unsupported)?;
    let start = offset(text, span.start)?;
    let end = offset(text, span.end)?;
    match value {
        Event::SequenceStart(..) if text[..end].ends_with('[') => {
            let empty = matches!(events.next(), Some(Ok((Event::SequenceEnd, _))));
            let mut entries = flow(rules, &[]);
            entries.pop();
            if !empty {
                entries.push_str(", ");
            }
            Ok(replace(text, end..end, &entries[1..]))
        }
        Event::SequenceStart(..) => {
            // The opener points at the dash in an indented list, or just
            // after the dash and its whitespace in an indentless list.
            let line = text[..end].rfind('\n').map_or(0, |at| at + 1);
            let prefix = &text[line..end];
            let indent = prefix.len() - prefix.trim_start().len();
            let dash = line + indent;
            if !text[dash..].starts_with('-') {
                return Err(Unsupported);
            }
            let indent = " ".repeat(indent);
            let newline = newline(text);
            let mut entries = String::new();
            for rule in rules {
                let _ = write!(entries, "- {}{newline}{indent}", serde_json::json!(rule));
            }
            Ok(replace(text, dash..dash, &entries))
        }
        Event::Alias(id) => {
            let refs = References::read(text)?;
            let base = refs.rule_list(*refs.anchors.get(&id).ok_or(Unsupported)?)?;
            Ok(replace(text, start..end, &flow(rules, &base)))
        }
        value if is_null(&value) => {
            let list = flow(rules, &[]);
            if text[start..end].trim().is_empty() {
                // For an implicit null the parser points at the next token.
                let key_end = offset(text, key_end)?;
                let mut at = key_end;
                for line in text[key_end..].split_inclusive('\n') {
                    let content = line.trim_start();
                    if content.starts_with(':') {
                        at += line.len() - content.len() + 1;
                        break;
                    }
                    if !content.is_empty() && !content.starts_with('#') {
                        return Err(Unsupported);
                    }
                    at += line.len();
                }
                if !text[..at].ends_with(':') {
                    return Err(Unsupported);
                }
                Ok(replace(text, at..at, &format!(" {list}")))
            } else {
                Ok(replace(text, start..end, &list))
            }
        }
        _ => Err(Unsupported),
    }
}

fn is_null(event: &Event<'_>) -> bool {
    matches!(
        event,
        Event::Scalar(value, ScalarStyle::Plain, ..)
            if matches!(value.as_ref(), "" | "~" | "null" | "Null" | "NULL")
    )
}

fn is_merge(event: &Event<'_>) -> bool {
    matches!(event, Event::Scalar(key, ScalarStyle::Plain, _, None) if key == "<<")
        || matches!(event, Event::Scalar(key, _, _, Some(tag)) if key == "<<" && tag.is_yaml_core_schema() && tag.suffix == "merge")
}

/// An event index for resolving rules supplied through YAML aliases or merges.
/// Each entry points past its whole node, so a nested value can be skipped.
struct References<'a> {
    nodes: Vec<(Event<'a>, usize)>,
    anchors: HashMap<usize, usize>,
}

impl<'a> References<'a> {
    fn read(text: &'a str) -> Result<Self, Unsupported> {
        let mut nodes: Vec<(Event<'a>, usize)> = Vec::new();
        let mut anchors = HashMap::new();
        let mut open: Vec<usize> = Vec::new();
        for event in Parser::new_from_str(text) {
            let (event, _) = event.map_err(|_| Unsupported)?;
            let at = nodes.len();
            let next = at + 1;
            let anchor = match event {
                Event::MappingStart(id, _) | Event::SequenceStart(id, _) => {
                    open.push(at);
                    id
                }
                Event::Scalar(_, _, id, _) => id,
                Event::MappingEnd | Event::SequenceEnd => {
                    let start = open.pop().ok_or(Unsupported)?;
                    nodes[start].1 = next;
                    0
                }
                _ => 0,
            };
            if anchor != 0 {
                anchors.insert(anchor, at);
            }
            nodes.push((event, next));
        }
        Ok(Self { nodes, anchors })
    }

    fn resolve(&self, at: usize) -> Result<usize, Unsupported> {
        match self.nodes[at].0 {
            Event::Alias(id) => self.anchors.get(&id).copied().ok_or(Unsupported),
            _ => Ok(at),
        }
    }

    fn children(&self, at: usize) -> impl Iterator<Item = usize> + '_ {
        let end = self.nodes[at].1 - 1;
        std::iter::successors(Some(at + 1).filter(|&first| first < end), move |&at| {
            let next = self.nodes[at].1;
            (next < end).then_some(next)
        })
    }

    fn inherited_rules(&self) -> Result<Vec<Cow<'a, str>>, Unsupported> {
        let root = self
            .nodes
            .iter()
            .position(|(event, _)| matches!(event, Event::MappingStart(..)))
            .ok_or(Unsupported)?;
        self.mapping_rules(root, &mut HashSet::new())?
            .map_or_else(|| Ok(vec![]), |at| self.rule_list(at))
    }

    fn mapping_rules(
        &self,
        at: usize,
        seen: &mut HashSet<usize>,
    ) -> Result<Option<usize>, Unsupported> {
        if !matches!(self.nodes[at].0, Event::MappingStart(..)) || !seen.insert(at) {
            return Err(Unsupported);
        }
        let mut children = self.children(at);
        let mut merge = None;
        while let Some(key) = children.next() {
            let value = children.next().ok_or(Unsupported)?;
            let key = &self.nodes[self.resolve(key)?].0;
            if matches!(key, Event::Scalar(name, ..) if name == "rules") {
                seen.remove(&at);
                return Ok(Some(value));
            }
            if is_merge(key) {
                merge = Some(self.resolve(value)?);
            }
        }
        let result = match merge {
            Some(merge) => self.merge_rules(merge, seen),
            None => Ok(None),
        };
        seen.remove(&at);
        result
    }

    fn merge_rules(
        &self,
        at: usize,
        seen: &mut HashSet<usize>,
    ) -> Result<Option<usize>, Unsupported> {
        if matches!(self.nodes[at].0, Event::SequenceStart(..)) {
            // YAML gives earlier mappings in a merge sequence priority.
            for child in self.children(at) {
                if let Some(rules) = self.mapping_rules(self.resolve(child)?, seen)? {
                    return Ok(Some(rules));
                }
            }
            Ok(None)
        } else {
            self.mapping_rules(at, seen)
        }
    }

    fn rule_list(&self, at: usize) -> Result<Vec<Cow<'a, str>>, Unsupported> {
        let at = self.resolve(at)?;
        match self.nodes[at].0 {
            Event::SequenceStart(..) => {
                let mut rules = Vec::new();
                for child in self.children(at) {
                    match &self.nodes[self.resolve(child)?].0 {
                        value if is_null(value) => {}
                        Event::Scalar(rule, ..) => rules.push(rule.clone()),
                        _ => return Err(Unsupported),
                    }
                }
                Ok(rules)
            }
            ref value if is_null(value) => Ok(vec![]),
            _ => Err(Unsupported),
        }
    }
}

fn flow(rules: &[String], base: &[Cow<'_, str>]) -> String {
    serde_json::json!(
        rules
            .iter()
            .map(String::as_str)
            .chain(base.iter().map(AsRef::as_ref))
            .collect::<Vec<_>>()
    )
    .to_string()
}

fn newline(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

fn offset(text: &str, marker: Marker) -> Result<usize, Unsupported> {
    text.char_indices()
        .map(|(at, _)| at)
        .chain(std::iter::once(text.len()))
        .nth(marker.index())
        .ok_or(Unsupported)
}

fn replace(text: &str, range: std::ops::Range<usize>, with: &str) -> String {
    let mut result = String::with_capacity(text.len() + with.len());
    result.push_str(&text[..range.start]);
    result.push_str(with);
    result.push_str(&text[range.end..]);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_rules_and_yaml_comments_keep_their_bytes_and_order() {
        let rules = [
            "AND,((DOMAIN,api.rua.plus),(DST-PORT,29888)),DIRECT".to_owned(),
            "DOMAIN,测试.example,策略 #1".to_owned(),
        ];
        let a = serde_json::json!(rules[0]);
        let b = serde_json::json!(rules[1]);
        for (yaml, expected) in [
            (
                "x: 选项\r\nrules: # keep\r\n  # keep\r\n  - 'MATCH,DIRECT' # last\r\n",
                format!(
                    "x: 选项\r\nrules: # keep\r\n  # keep\r\n  - {a}\r\n  - {b}\r\n  - 'MATCH,DIRECT' # last\r\n"
                ),
            ),
            (
                "rules:\n- MATCH,DIRECT\nproxies: []",
                format!("rules:\n- {a}\n- {b}\n- MATCH,DIRECT\nproxies: []"),
            ),
            (
                "rules: &list ['MATCH,DIRECT'] # keep",
                format!("rules: &list [{a},{b}, 'MATCH,DIRECT'] # keep"),
            ),
            (
                "sample: &list [&last 'MATCH,DIRECT', *last]\nrules: *list # keep",
                format!(
                    "sample: &list [&last 'MATCH,DIRECT', *last]\nrules: [{a},{b},\"MATCH,DIRECT\",\"MATCH,DIRECT\"] # keep"
                ),
            ),
        ] {
            let merged = prepend(yaml, &rules).unwrap();
            assert_eq!(merged, expected);
            assert!(Parser::new_from_str(&merged).all(|event| event.is_ok()));
        }
    }

    #[test]
    fn prepend_creates_a_rule_list_for_empty_or_missing_rules() {
        let rule = "MATCH,DIRECT".to_owned();
        let list = "[\"MATCH,DIRECT\"]";
        for (yaml, expected) in [
            ("proxies: []", format!("rules: {list}\nproxies: []")),
            ("rules: []", format!("rules: {list}")),
            ("rules: null # keep", format!("rules: {list} # keep")),
            (
                "rules: # keep\nproxies: []",
                format!("rules: {list} # keep\nproxies: []"),
            ),
            ("rules:", format!("rules: {list}")),
        ] {
            let merged = prepend(yaml, std::slice::from_ref(&rule)).unwrap();
            assert_eq!(merged, expected);
            assert!(Parser::new_from_str(&merged).all(|event| event.is_ok()));
        }
    }

    #[test]
    fn rules_inherited_through_yaml_merges_follow_the_first_mapping_that_defines_them() {
        let yaml = concat!(
            "defaults: &defaults {rules: ['MATCH,DIRECT']}\n",
            "nested: &nested {<<: *defaults}\n",
            "<<: [{port: 0}, *nested, {rules: ['MATCH,REJECT']}]\n",
        );
        let rules = ["DOMAIN,example.test,DIRECT".to_owned()];
        let merged = prepend(yaml, &rules).unwrap();
        assert_eq!(
            merged,
            format!("rules: [\"DOMAIN,example.test,DIRECT\",\"MATCH,DIRECT\"]\n{yaml}")
        );
        assert!(Parser::new_from_str(&merged).all(|event| event.is_ok()));

        let explicit = format!("{yaml}rules: []\n");
        assert_eq!(
            prepend(&explicit, &rules).unwrap(),
            format!("{yaml}rules: [\"DOMAIN,example.test,DIRECT\"]\n")
        );
    }
}

//! The license tree of the settings window, read from ACKNOWLEDGEMENTS.md.

use slint::{ModelRc, SharedString, VecModel};
use std::collections::HashSet;
use std::rc::Rc;

use super::components::{LicenseRow, LicenseRowKind};

/// Written by scripts/generate-licenses.mjs: `## kind | copyright line | count`
/// sections with `- name | license | url` bullets and the license text,
/// indented by 4 spaces.
const ACKNOWLEDGEMENTS: &str = include_str!("../../ACKNOWLEDGEMENTS.md");

/// Lines per row, so that only the visible part of a long text is laid out.
const TEXT_ROW_LINES: usize = 25;

struct Component {
    name: &'static str,
    license: &'static str,
    url: &'static str,
    note: Option<&'static str>,
}

/// Components with the same license text.
struct Group {
    kind: &'static str,
    detail: &'static str,
    components: Vec<Component>,
    text: Vec<&'static str>,
}

fn parse(text: &'static str) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for line in text.lines() {
        if let Some(title) = line.strip_prefix("## ") {
            let mut fields = title.split(" | ");
            groups.push(Group {
                kind: fields.next().unwrap_or_default(),
                detail: fields.next().unwrap_or_default(),
                components: Vec::new(),
                text: Vec::new(),
            });
            continue;
        }
        let Some(group) = groups.last_mut() else {
            continue;
        };
        if let Some(component) = line.strip_prefix("- ") {
            let mut fields = component.split(" | ");
            let mut next = || fields.next().unwrap_or_default();
            group.components.push(Component {
                name: next(),
                license: next(),
                url: next(),
                note: fields.next(),
            });
        } else if line.is_empty() || line.starts_with("    ") {
            group.text.push(line.get(4..).unwrap_or_default());
        }
    }
    for group in &mut groups {
        let used = |line: &&str| !line.trim().is_empty();
        let end = group.text.iter().rposition(used).map_or(0, |i| i + 1);
        group.text.truncate(end);
        let start = group.text.iter().position(used).unwrap_or(0);
        group.text.drain(..start);
    }
    groups
}

fn count(n: usize) -> String {
    format!("{n} component{}", if n == 1 { "" } else { "s" })
}

impl Group {
    fn title(&self) -> String {
        if !self.detail.is_empty() {
            return self.detail.to_string();
        }
        let names: Vec<_> = self.components.iter().map(|c| c.name).collect();
        match names.len() {
            0..=3 => names.join(", "),
            n => format!("{} and {} more", names[..3].join(", "), n - 3),
        }
    }
}

/// What can be folded: a kind, or a group within a kind (by its index).
#[derive(Clone, PartialEq, Eq, Hash)]
enum Node {
    Kind(&'static str),
    Group(usize),
}

pub struct Licenses {
    groups: Vec<Group>,
    open: HashSet<Node>,
    /// The node each row folds.
    nodes: Vec<Option<Node>>,
    rows: Rc<VecModel<LicenseRow>>,
}

impl Licenses {
    pub fn new() -> Licenses {
        let mut licenses = Licenses {
            groups: parse(ACKNOWLEDGEMENTS),
            open: HashSet::new(),
            nodes: Vec::new(),
            rows: Rc::default(),
        };
        licenses.update();
        licenses
    }

    pub fn model(&self) -> ModelRc<LicenseRow> {
        self.rows.clone().into()
    }

    pub fn toggle(&mut self, row: usize) {
        if let Some(Some(node)) = self.nodes.get(row).cloned() {
            if !self.open.remove(&node) {
                self.open.insert(node);
            }
            self.update();
        }
    }

    fn update(&mut self) {
        let (nodes, rows): (Vec<_>, Vec<_>) = self.visible().into_iter().unzip();
        self.nodes = nodes;
        // Keep the rows before the change, so the list stays where it is.
        use slint::Model;
        let same = rows
            .iter()
            .zip(self.rows.iter())
            .take_while(|(a, b)| **a == *b)
            .count();
        let same_end = rows[same..]
            .iter()
            .rev()
            .zip((same..self.rows.row_count()).rev())
            .take_while(|(a, i)| self.rows.row_data(*i).as_ref() == Some(*a))
            .count();
        for i in (same..self.rows.row_count() - same_end).rev() {
            self.rows.remove(i);
        }
        let new = rows.len() - same_end;
        for (i, row) in rows.into_iter().enumerate().take(new).skip(same) {
            self.rows.insert(i, row);
        }
    }

    fn visible(&self) -> Vec<(Option<Node>, LicenseRow)> {
        let mut kinds: Vec<&str> = Vec::new();
        for group in &self.groups {
            if !kinds.contains(&group.kind) {
                kinds.push(group.kind);
            }
        }
        let mut rows = Vec::new();
        for kind in kinds {
            let groups = || {
                self.groups
                    .iter()
                    .enumerate()
                    .filter(move |(_, g)| g.kind == kind)
            };
            let names: HashSet<_> = groups()
                .flat_map(|(_, g)| g.components.iter().map(|c| c.name))
                .collect();
            let node = Node::Kind(kind);
            let expanded = self.open.contains(&node);
            let row = LicenseRow {
                kind: LicenseRowKind::Kind,
                text: kind.into(),
                detail: count(names.len()).into(),
                url: SharedString::new(),
                expanded,
            };
            rows.push((Some(node), row));
            if expanded {
                for (i, group) in groups() {
                    self.group_rows(i, group, &mut rows);
                }
            }
        }
        rows
    }

    fn group_rows(&self, i: usize, group: &Group, rows: &mut Vec<(Option<Node>, LicenseRow)>) {
        let node = Node::Group(i);
        let expanded = self.open.contains(&node);
        let single = group.components.len() == 1 && group.detail.is_empty();
        let detail = if single {
            String::new()
        } else {
            count(group.components.len())
        };
        let row = LicenseRow {
            kind: LicenseRowKind::Group,
            text: group.title().into(),
            detail: detail.into(),
            url: SharedString::new(),
            expanded,
        };
        rows.push((Some(node), row));
        if !expanded {
            return;
        }
        for component in &group.components {
            let note = component.note.map(|n| format!(" ({n})"));
            let row = LicenseRow {
                kind: LicenseRowKind::Component,
                text: component.name.into(),
                detail: format!("{}{}", component.license, note.unwrap_or_default()).into(),
                url: component.url.into(),
                expanded: false,
            };
            rows.push((None, row));
        }
        for lines in group.text.chunks(TEXT_ROW_LINES) {
            let row = LicenseRow {
                kind: LicenseRowKind::Text,
                text: lines.join("\n").into(),
                detail: SharedString::new(),
                url: SharedString::new(),
                expanded: false,
            };
            rows.push((None, row));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::Model;

    #[test]
    fn sections_are_parsed() {
        let groups = parse(
            "# Title\n\nIntro\n\n## MIT | Copyright A | 2\n\n- one | MIT | https://a\n\
             - two | MIT OR Apache-2.0 | https://b | changed\n\n    Line 1\n\n      Line 2\n\n\
             ## Apache-2.0 |  | 1\n\n- three | Apache-2.0 | https://c\n",
        );
        assert_eq!(groups.len(), 2);
        assert_eq!((groups[0].kind, groups[0].detail), ("MIT", "Copyright A"));
        assert_eq!(groups[0].components[1].note, Some("changed"));
        assert_eq!(groups[0].text, ["Line 1", "", "  Line 2"]);
        assert_eq!(groups[1].title(), "three");
    }

    #[test]
    fn rows_fold_and_unfold() {
        let mut licenses = Licenses::new();
        let kinds: Vec<_> = licenses.rows.iter().collect();
        assert!(kinds.len() > 1);
        assert!(kinds.iter().all(|r| r.kind == LicenseRowKind::Kind));

        licenses.toggle(0);
        let row = licenses.rows.row_data(1).unwrap();
        assert_eq!(row.kind, LicenseRowKind::Group);
        licenses.toggle(1);
        let row = licenses.rows.row_data(2).unwrap();
        assert_eq!(row.kind, LicenseRowKind::Component);
        assert!(row.url.starts_with("https://"));
        let last = licenses.rows.iter().last();
        assert_eq!(last, kinds.last().cloned());
        assert_eq!(licenses.nodes.len(), licenses.rows.row_count());

        licenses.toggle(0);
        assert_eq!(licenses.rows.iter().collect::<Vec<_>>(), kinds);
    }
}

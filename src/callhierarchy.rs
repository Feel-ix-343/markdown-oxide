//! LSP call hierarchy for Markdown links (issue #472).
//!
//! - A call hierarchy item is a note (file), a heading section, or an indexed block.
//! - Outgoing calls are the forward links from the item (the whole note, or the lines of the
//!   heading section / block), grouped by link target.
//! - Incoming calls are the backlinks to the item, grouped by the note that contains them.
//!   Links to a note's headings or blocks count as backlinks to the note itself.
//!
//! Unresolved links (targets that do not exist in the vault) are skipped, since a call
//! hierarchy item must point at a real document.

use std::path::{Path, PathBuf};

use itertools::Itertools;
use serde::{Deserialize, Serialize};
use tower_lsp::lsp_types::{
    CallHierarchyIncomingCall, CallHierarchyItem, CallHierarchyOutgoingCall, Position, Range,
    SymbolKind, Url,
};

use crate::vault::{Reference, Referenceable, Vault};

/// What a [`CallHierarchyItem`] stands for; serialized into the item's `data` so the
/// incoming/outgoing requests can resolve it again.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", content = "name", rename_all = "lowercase")]
enum Target {
    File,
    Heading(String),
    Block(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Node {
    path: PathBuf,
    target: Target,
}

impl Node {
    fn from_referenceable(referenceable: &Referenceable) -> Option<Node> {
        let (path, target) = match referenceable {
            Referenceable::File(path, _) => (path, Target::File),
            Referenceable::Heading(path, heading) => {
                (path, Target::Heading(heading.heading_text.clone()))
            }
            Referenceable::IndexedBlock(path, block) => (path, Target::Block(block.index.clone())),
            _ => return None,
        };
        Some(Node {
            path: (*path).clone(),
            target,
        })
    }

    fn file(path: &Path) -> Node {
        Node {
            path: path.to_path_buf(),
            target: Target::File,
        }
    }

    /// Resolve back to the vault's referenceable; `None` if it no longer exists.
    fn referenceable<'a>(&self, vault: &'a Vault) -> Option<Referenceable<'a>> {
        let (path, md_file) = vault.md_files.get_key_value(&self.path)?;
        match &self.target {
            Target::File => Some(Referenceable::File(path, md_file)),
            Target::Heading(text) => md_file
                .headings
                .iter()
                .find(|h| &h.heading_text == text)
                .map(|h| Referenceable::Heading(path, h)),
            Target::Block(index) => md_file
                .indexed_blocks
                .iter()
                .find(|b| &b.index == index)
                .map(|b| Referenceable::IndexedBlock(path, b)),
        }
    }

    /// `(range, selection_range)` of the item.
    fn ranges(&self, vault: &Vault) -> Option<(Range, Range)> {
        let md_file = vault.md_files.get(&self.path)?;
        match &self.target {
            Target::File => {
                let last_line = vault
                    .ropes
                    .get(&self.path)
                    .map(|rope| rope.len_lines().saturating_sub(1))
                    .unwrap_or(0) as u32;
                let start = Position::new(0, 0);
                Some((
                    Range::new(start, self.line_end(vault, last_line)),
                    Range::new(start, start),
                ))
            }
            Target::Heading(text) => {
                let heading = md_file.headings.iter().find(|h| &h.heading_text == text)?;
                let (start, end) = self.line_span(vault)?;
                let end = self.line_end(vault, end).max(heading.range.end);
                Some((Range::new(Position::new(start, 0), end), *heading.range))
            }
            Target::Block(index) => {
                let block = md_file.indexed_blocks.iter().find(|b| &b.index == index)?;
                Some((*block.range, *block.range))
            }
        }
    }

    /// Position at the end of `line` (excluding the line break).
    fn line_end(&self, vault: &Vault, line: u32) -> Position {
        let character = vault
            .ropes
            .get(&self.path)
            .and_then(|rope| rope.get_line(line as usize))
            .map(|l| {
                let s = l.to_string();
                s.trim_end_matches(['\n', '\r']).encode_utf16().count() as u32
            })
            .unwrap_or(0);
        Position::new(line, character)
    }

    /// Inclusive line span whose links are the item's outgoing links.
    fn line_span(&self, vault: &Vault) -> Option<(u32, u32)> {
        let md_file = vault.md_files.get(&self.path)?;
        match &self.target {
            Target::File => Some((0, u32::MAX)),
            Target::Heading(text) => {
                let (i, heading) = md_file
                    .headings
                    .iter()
                    .find_position(|h| &h.heading_text == text)?;
                let start = heading.range.start.line;
                // Section ends right before the next heading of the same or higher level.
                let end = md_file
                    .headings
                    .iter()
                    .skip(i + 1)
                    .filter(|h| h.range.start.line > start && h.level.0 <= heading.level.0)
                    .map(|h| h.range.start.line - 1)
                    .min()
                    .unwrap_or_else(|| {
                        vault
                            .ropes
                            .get(&self.path)
                            .map(|rope| rope.len_lines().saturating_sub(1) as u32)
                            .unwrap_or(u32::MAX)
                    });
                Some((start, end.max(start)))
            }
            Target::Block(index) => {
                let block = md_file.indexed_blocks.iter().find(|b| &b.index == index)?;
                Some((block.range.start.line, block.range.end.line))
            }
        }
    }

    fn to_item(&self, vault: &Vault) -> Option<CallHierarchyItem> {
        let uri = Url::from_file_path(&self.path).ok()?;
        let (range, selection_range) = self.ranges(vault)?;
        let file_name = self
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        let relative = self
            .path
            .strip_prefix(vault.root_dir())
            .unwrap_or(&self.path)
            .to_string_lossy()
            .to_string();
        let (name, kind, detail) = match &self.target {
            Target::File => (file_name, SymbolKind::FILE, relative),
            Target::Heading(text) => (
                text.clone(),
                SymbolKind::STRUCT,
                format!("{file_name}#{text}"),
            ),
            Target::Block(index) => (
                format!("^{index}"),
                SymbolKind::KEY,
                format!("{file_name}#^{index}"),
            ),
        };
        Some(CallHierarchyItem {
            name,
            kind,
            tags: None,
            detail: Some(detail),
            uri,
            range,
            selection_range,
            data: serde_json::to_value(&self.target).ok(),
        })
    }

    fn from_item(item: &CallHierarchyItem) -> Option<Node> {
        let path = item.uri.to_file_path().ok()?;
        let target = item
            .data
            .clone()
            .and_then(|data| serde_json::from_value(data).ok())
            .unwrap_or(Target::File);
        Some(Node { path, target })
    }
}

/// Only note/heading/block links take part in the hierarchy (not tags, footnotes or link refs).
fn is_link(reference: &Reference) -> bool {
    matches!(
        reference,
        Reference::WikiFileLink(..)
            | Reference::WikiHeadingLink(..)
            | Reference::WikiIndexedBlockLink(..)
            | Reference::MDFileLink(..)
            | Reference::MDHeadingLink(..)
            | Reference::MDIndexedBlockLink(..)
    )
}

pub fn prepare(vault: &Vault, path: &Path, position: Position) -> Option<Vec<CallHierarchyItem>> {
    if let Some(reference) = vault
        .select_reference_at_position(path, position)
        .filter(|r| is_link(r))
    {
        let items = vault
            .select_referenceables_for_reference(reference, path)
            .iter()
            .filter_map(Node::from_referenceable)
            .unique()
            .filter_map(|node| node.to_item(vault))
            .collect_vec();
        // Unresolved link under the cursor: nothing to show.
        return Some(items);
    }

    let node = vault
        .select_referenceable_at_position(path, position)
        .and_then(|r| Node::from_referenceable(&r))
        .unwrap_or_else(|| Node::file(path));
    Some(vec![node.to_item(vault)?])
}

pub fn outgoing(vault: &Vault, item: &CallHierarchyItem) -> Option<Vec<CallHierarchyOutgoingCall>> {
    let node = Node::from_item(item)?;
    node.referenceable(vault)?;
    let (start, end) = node.line_span(vault)?;

    let links = vault
        .select_references(Some(&node.path))?
        .into_iter()
        .filter(|(_, r)| is_link(r))
        .filter(|(_, r)| r.data().range.start.line >= start && r.data().range.start.line <= end)
        .collect_vec();
    if links.is_empty() {
        return Some(vec![]);
    }

    let candidates = vault
        .select_referenceable_nodes(None)
        .into_iter()
        .filter(|r| !r.is_unresolved())
        .filter_map(|r| Some((Node::from_referenceable(&r)?, r)))
        .collect_vec();

    let calls = links
        .iter()
        .flat_map(|(ref_path, reference)| {
            candidates
                .iter()
                .filter(|(_, r)| reference.references(vault.root_dir(), ref_path, r))
                .map(|(target, _)| (target.clone(), *reference.data().range))
                .unique_by(|(target, _)| target.clone())
                .collect_vec()
        })
        .into_group_map()
        .into_iter()
        .sorted_by(|a, b| a.0.cmp(&b.0))
        .filter_map(|(target, ranges)| {
            Some(CallHierarchyOutgoingCall {
                to: target.to_item(vault)?,
                from_ranges: sorted_ranges(ranges),
            })
        })
        .collect();

    Some(calls)
}

pub fn incoming(vault: &Vault, item: &CallHierarchyItem) -> Option<Vec<CallHierarchyIncomingCall>> {
    let node = Node::from_item(item)?;
    let referenceable = node.referenceable(vault)?;

    let calls = vault
        .select_references_for_referenceable(&referenceable)?
        .into_iter()
        .filter(|(_, r)| is_link(r))
        .map(|(path, r)| (Node::file(path), *r.data().range))
        .into_group_map()
        .into_iter()
        .sorted_by(|a, b| a.0.cmp(&b.0))
        .filter_map(|(source, ranges)| {
            Some(CallHierarchyIncomingCall {
                from: source.to_item(vault)?,
                from_ranges: sorted_ranges(ranges),
            })
        })
        .collect();

    Some(calls)
}

fn sorted_ranges(ranges: Vec<Range>) -> Vec<Range> {
    ranges
        .into_iter()
        .sorted_by_key(|r| (r.start.line, r.start.character))
        .dedup()
        .collect()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use tower_lsp::lsp_types::{ClientCapabilities, Position, Range, SymbolKind};

    use super::{incoming, outgoing, prepare};
    use crate::config::Settings;
    use crate::vault::Vault;

    fn fixture(name: &str) -> (PathBuf, Vault) {
        let dir = std::env::temp_dir().join(format!(
            "oxide-callhierarchy-{}-{}",
            name,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("A.md"),
            "# A\n\nSee [[B]] and [[B#Heading]].\n\n## Section\n\nSelf [[A]] and [[Missing]] and [[B]].\n",
        )
        .unwrap();
        fs::write(dir.join("B.md"), "# B\n\n## Heading\n\ntext ^blk\n").unwrap();
        fs::write(dir.join("C.md"), "Back to [[A]] and [[B#^blk]].\n").unwrap();
        let settings = Settings::new(&dir, &ClientCapabilities::default()).unwrap();
        let vault = Vault::construct_vault(&settings, &dir).unwrap();
        (dir, vault)
    }

    fn range(l1: u32, c1: u32, l2: u32, c2: u32) -> Range {
        Range::new(Position::new(l1, c1), Position::new(l2, c2))
    }

    #[test]
    fn prepare_file_heading_and_link() {
        let (dir, vault) = fixture("prepare");
        let a = dir.join("A.md");

        // Plain text -> the note itself.
        let items = prepare(&vault, &a, Position::new(2, 1)).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "A");
        assert_eq!(items[0].kind, SymbolKind::FILE);

        // On a heading -> the heading.
        let items = prepare(&vault, &a, Position::new(4, 4)).unwrap();
        assert_eq!(items[0].name, "Section");
        assert_eq!(items[0].kind, SymbolKind::STRUCT);

        // On a heading link -> its target heading in B.
        let items = prepare(&vault, &a, Position::new(2, 20)).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "Heading");
        assert!(items[0].uri.path().ends_with("B.md"));

        // On an unresolved link -> nothing.
        let items = prepare(&vault, &a, Position::new(6, 22)).unwrap();
        assert!(items.is_empty());
    }

    #[test]
    fn outgoing_from_file_and_section() {
        let (dir, vault) = fixture("outgoing");
        let a = dir.join("A.md");

        let file_item = prepare(&vault, &a, Position::new(0, 0)).unwrap().remove(0);
        let calls = outgoing(&vault, &file_item).unwrap();
        let summary = calls
            .iter()
            .map(|c| (c.to.name.as_str(), c.from_ranges.clone()))
            .collect::<Vec<_>>();
        assert_eq!(
            summary,
            vec![
                // Self link, unresolved [[Missing]] skipped.
                ("A", vec![range(6, 5, 6, 10)]),
                ("B", vec![range(2, 4, 2, 9), range(6, 31, 6, 36)]),
                ("Heading", vec![range(2, 14, 2, 27)]),
            ]
        );

        // Only links inside "## Section".
        let section = prepare(&vault, &a, Position::new(4, 4)).unwrap().remove(0);
        let calls = outgoing(&vault, &section).unwrap();
        let names = calls.iter().map(|c| c.to.name.as_str()).collect::<Vec<_>>();
        assert_eq!(names, vec!["A", "B"]);
        assert_eq!(calls[1].from_ranges, vec![range(6, 31, 6, 36)]);
    }

    #[test]
    fn incoming_to_file_heading_and_block() {
        let (dir, vault) = fixture("incoming");
        let a = dir.join("A.md");
        let b = dir.join("B.md");

        // A: from C and from its own self link.
        let a_item = prepare(&vault, &a, Position::new(2, 1)).unwrap().remove(0);
        let calls = incoming(&vault, &a_item).unwrap();
        let summary = calls
            .iter()
            .map(|c| (c.from.name.as_str(), c.from_ranges.clone()))
            .collect::<Vec<_>>();
        assert_eq!(
            summary,
            vec![
                ("A", vec![range(6, 5, 6, 10)]),
                ("C", vec![range(0, 8, 0, 13)])
            ]
        );

        // B (file): heading and block links roll up to the file.
        let b_item = prepare(&vault, &b, Position::new(3, 0)).unwrap().remove(0);
        assert_eq!(b_item.name, "B");
        let calls = incoming(&vault, &b_item).unwrap();
        let summary = calls
            .iter()
            .map(|c| (c.from.name.as_str(), c.from_ranges.len()))
            .collect::<Vec<_>>();
        assert_eq!(summary, vec![("A", 3), ("C", 1)]);

        // B#Heading: only the heading link.
        let heading = prepare(&vault, &b, Position::new(2, 4)).unwrap().remove(0);
        assert_eq!(heading.name, "Heading");
        let calls = incoming(&vault, &heading).unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].from.name, "A");
        assert_eq!(calls[0].from_ranges, vec![range(2, 14, 2, 27)]);

        // B#^blk: only C.
        let block = prepare(&vault, &b, Position::new(4, 7)).unwrap().remove(0);
        assert_eq!(block.name, "^blk");
        let calls = incoming(&vault, &block).unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].from.name, "C");
    }
}

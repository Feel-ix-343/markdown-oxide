//! LSP call hierarchy for Markdown links (`main`'s `callhierarchy.rs`, #472/#619).
//!
//! - A call hierarchy item is a note (file), a heading section, or an indexed block.
//! - Outgoing calls are the forward links from the item (the whole note, or the lines of the
//!   heading section / block), grouped by link target.
//! - Incoming calls are the backlinks to the item, grouped by the note that contains them.
//!   Links to a note's headings or blocks count as backlinks to the note itself, but only
//!   when the heading / block exists.
//!
//! Unresolved links are skipped, since a call hierarchy item must point at a real document.
//! Items carry `main`'s `data` (`{"kind": "file" | "heading" | "block", ...}`) so that items
//! prepared by either implementation resolve the same way.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tower_lsp::lsp_types::{
    CallHierarchyIncomingCall, CallHierarchyItem, CallHierarchyOutgoingCall, Position, Range,
    SymbolKind, Url,
};

use super::Ctx;
use crate::index::{FileId, Vault};
use crate::model::{ParsedDoc, RefKind, Reference};
use crate::query::{self, Target};

/// What a [`CallHierarchyItem`] stands for; serialized into the item's `data`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum ItemTarget {
    File,
    /// `occurrence` tells apart headings with the same text in one note (0 = first).
    Heading {
        name: String,
        #[serde(default)]
        occurrence: usize,
    },
    Block {
        name: String,
    },
}

/// Ordered like `main` (path, then file < heading < block), which sorts the calls.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Node {
    path: PathBuf,
    target: ItemTarget,
}

impl Node {
    fn file(path: &Path) -> Node {
        Node {
            path: path.to_path_buf(),
            target: ItemTarget::File,
        }
    }

    /// File, heading and block targets; None for everything else.
    fn from_target(vault: &Vault, target: &Target) -> Option<Node> {
        let (file, item) = match target {
            Target::File(f) => (*f, ItemTarget::File),
            Target::Heading(f, i) => {
                let headings = &vault.doc(*f)?.headings;
                let name = &headings.get(*i)?.text;
                let occurrence = headings[..*i].iter().filter(|h| &h.text == name).count();
                (
                    *f,
                    ItemTarget::Heading {
                        name: name.clone(),
                        occurrence,
                    },
                )
            }
            Target::Block(f, i) => (
                *f,
                ItemTarget::Block {
                    name: vault.doc(*f)?.block_ids.get(*i)?.index.clone(),
                },
            ),
            _ => return None,
        };
        Some(Node {
            path: vault.path(file)?.to_path_buf(),
            target: item,
        })
    }

    fn from_item(item: &CallHierarchyItem) -> Option<Node> {
        let path = item.uri.to_file_path().ok()?;
        let target = item
            .data
            .clone()
            .and_then(|data| serde_json::from_value(data).ok())
            .unwrap_or(ItemTarget::File);
        Some(Node { path, target })
    }

    /// Back to the vault's target; None if it no longer exists.
    fn resolve<'a>(&self, vault: &'a Vault) -> Option<(FileId, &'a ParsedDoc, Target)> {
        let file = vault.file_id(&self.path)?;
        let doc = vault.doc(file)?;
        let target = match &self.target {
            ItemTarget::File => Target::File(file),
            ItemTarget::Heading { name, occurrence } => {
                Target::Heading(file, find_heading(doc, name, *occurrence)?)
            }
            ItemTarget::Block { name } => {
                Target::Block(file, doc.block_ids.iter().position(|b| &b.index == name)?)
            }
        };
        Some((file, doc, target))
    }

    /// Inclusive line span whose links are the item's outgoing links.
    fn line_span(doc: &ParsedDoc, target: &Target) -> Option<(u32, u32)> {
        match target {
            Target::File(_) => Some((0, u32::MAX)),
            Target::Heading(_, i) => {
                let heading = doc.headings.get(*i)?;
                let start = heading.range.start.line;
                // The section ends right before the next heading of the same or higher level.
                let end = doc.headings[i + 1..]
                    .iter()
                    .filter(|h| h.range.start.line > start && h.level <= heading.level)
                    .map(|h| h.range.start.line - 1)
                    .min()
                    .unwrap_or_else(|| doc.len_lines().saturating_sub(1) as u32);
                Some((start, end.max(start)))
            }
            Target::Block(_, i) => {
                let block = doc.block_ids.get(*i)?;
                Some((block.range.start.line, block.range.end.line))
            }
            _ => None,
        }
    }

    /// `(range, selection_range)` of the item.
    fn ranges(doc: &ParsedDoc, target: &Target) -> Option<(Range, Range)> {
        match target {
            Target::File(_) => {
                let last_line = doc.len_lines().saturating_sub(1) as u32;
                let start = Position::new(0, 0);
                Some((
                    Range::new(start, line_end_utf16(doc, last_line)),
                    Range::new(start, start),
                ))
            }
            Target::Heading(_, i) => {
                let heading = main_heading_range(doc, doc.headings.get(*i)?.range);
                let (start, end) = Node::line_span(doc, target)?;
                let end = line_end_utf16(doc, end).max(heading.end);
                Some((Range::new(Position::new(start, 0), end), heading))
            }
            Target::Block(_, i) => {
                let range = doc.block_ids.get(*i)?.range;
                Some((range, range))
            }
            _ => None,
        }
    }

    fn to_item(&self, vault: &Vault) -> Option<CallHierarchyItem> {
        let uri = Url::from_file_path(&self.path).ok()?;
        let (_, doc, target) = self.resolve(vault)?;
        let (range, selection_range) = Node::ranges(doc, &target)?;
        let file_name = self
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        let (name, kind, detail) = match &self.target {
            ItemTarget::File => {
                let relative = self
                    .path
                    .strip_prefix(vault.root())
                    .unwrap_or(&self.path)
                    .to_string_lossy()
                    .to_string();
                (file_name, SymbolKind::FILE, relative)
            }
            ItemTarget::Heading { name: text, .. } => (
                text.clone(),
                SymbolKind::STRUCT,
                format!("{file_name}#{text}"),
            ),
            ItemTarget::Block { name: index } => (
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
}

/// Index of the `occurrence`-th heading titled `name`.
fn find_heading(doc: &ParsedDoc, name: &str, occurrence: usize) -> Option<usize> {
    doc.headings
        .iter()
        .enumerate()
        .filter(|(_, h)| h.text == name)
        .nth(occurrence)
        .map(|(i, _)| i)
}

/// Position at the end of `line` (excluding the line break), in UTF-16 units as on `main`.
fn line_end_utf16(doc: &ParsedDoc, line: u32) -> Position {
    let character = doc
        .line_with_eol(line as usize)
        .map(|l| l.trim_end_matches(['\n', '\r']).encode_utf16().count() as u32)
        .unwrap_or(0);
    Position::new(line, character)
}

/// `main`'s heading range: from the `#` run to the end of the line (its heading pattern's
/// `.+` takes trailing whitespace, and a `\r`, into the match), in chars. v2's heading range
/// stops at the end of the trimmed text.
fn main_heading_range(doc: &ParsedDoc, range: Range) -> Range {
    let end = doc
        .line_with_eol(range.start.line as usize)
        .map(|l| l.strip_suffix('\n').unwrap_or(l).chars().count() as u32)
        .map_or(range.end, |c| Position::new(range.start.line, c));
    Range::new(range.start, end.max(range.end))
}

/// The link whose half-open range `[start, end)` contains `pos` (so the first character of
/// an adjacent link selects that link, and links wrapped over several lines are found).
fn link_at_position(doc: &ParsedDoc, pos: Position) -> Option<&Reference> {
    let p = (pos.line, pos.character);
    doc.references
        .iter()
        .filter(|r| r.kind.is_link())
        .find(|r| {
            (r.range.start.line, r.range.start.character) <= p
                && p < (r.range.end.line, r.range.end.character)
        })
}

/// textDocument/prepareCallHierarchy: the target of the link under the cursor (none for an
/// unresolved link), else the heading / block under the cursor, else the note.
pub fn prepare(ctx: &Ctx, path: &Path, pos: Position) -> Option<Vec<CallHierarchyItem>> {
    let vault = ctx.vault;
    let file = ctx.file(path)?;
    let doc = vault.doc(file)?;
    if let Some(reference) = link_at_position(doc, pos) {
        let mut nodes: Vec<Node> = Vec::new();
        for node in query::resolve_resolved(vault, file, reference)
            .iter()
            .filter_map(|t| Node::from_target(vault, t))
        {
            if !nodes.contains(&node) {
                nodes.push(node);
            }
        }
        return Some(nodes.iter().filter_map(|n| n.to_item(vault)).collect());
    }
    let node = Node::from_target(vault, &query::target_at(vault, file, pos))
        .unwrap_or_else(|| Node::file(path));
    Some(vec![node.to_item(vault)?])
}

/// callHierarchy/outgoingCalls: the item's resolved forward links, grouped by target.
pub fn outgoing(ctx: &Ctx, item: &CallHierarchyItem) -> Option<Vec<CallHierarchyOutgoingCall>> {
    let vault = ctx.vault;
    let node = Node::from_item(item)?;
    let (file, doc, target) = node.resolve(vault)?;
    let (start, end) = Node::line_span(doc, &target)?;

    let mut groups: BTreeMap<Node, Vec<Range>> = BTreeMap::new();
    for reference in doc
        .references
        .iter()
        .filter(|r| r.kind.is_link() && r.range.start.line >= start && r.range.start.line <= end)
    {
        let mut seen: Vec<Node> = Vec::new();
        for to in query::resolve_resolved(vault, file, reference)
            .iter()
            .filter_map(|t| Node::from_target(vault, t))
        {
            if !seen.contains(&to) {
                groups.entry(to.clone()).or_default().push(reference.range);
                seen.push(to);
            }
        }
    }
    Some(
        groups
            .into_iter()
            .filter_map(|(to, ranges)| {
                Some(CallHierarchyOutgoingCall {
                    to: to.to_item(vault)?,
                    from_ranges: sorted_ranges(ranges),
                })
            })
            .collect(),
    )
}

/// callHierarchy/incomingCalls: the item's backlinks, grouped by source note.
pub fn incoming(ctx: &Ctx, item: &CallHierarchyItem) -> Option<Vec<CallHierarchyIncomingCall>> {
    let vault = ctx.vault;
    let node = Node::from_item(item)?;
    let (file, _, target) = node.resolve(vault)?;

    // A note's backlinks include links to its headings and blocks, but only to ones that
    // exist: `[[Note#Deleted heading]]` is unresolved (and absent from outgoing calls).
    let resolves = |source: FileId, r: &Reference| match (&target, r.kind) {
        (
            Target::File(_),
            RefKind::WikiHeading | RefKind::WikiBlock | RefKind::MdHeading | RefKind::MdBlock,
        ) => query::resolve_resolved(vault, source, r)
            .iter()
            .any(|t| matches!(t, Target::Heading(f, _) | Target::Block(f, _) if *f == file)),
        _ => true,
    };

    let mut groups: BTreeMap<PathBuf, Vec<Range>> = BTreeMap::new();
    for loc in query::references_to(vault, &target) {
        let (Some(r), Some(source)) = (vault.reference(loc), vault.path(loc.file)) else {
            continue;
        };
        if r.kind.is_link() && resolves(loc.file, r) {
            groups
                .entry(source.to_path_buf())
                .or_default()
                .push(r.range);
        }
    }
    Some(
        groups
            .into_iter()
            .filter_map(|(source, ranges)| {
                Some(CallHierarchyIncomingCall {
                    from: Node::file(&source).to_item(vault)?,
                    from_ranges: sorted_ranges(ranges),
                })
            })
            .collect(),
    )
}

fn sorted_ranges(mut ranges: Vec<Range>) -> Vec<Range> {
    // Stable sort by start, then drop consecutive duplicates (as `main`).
    ranges.sort_by_key(|r| (r.start.line, r.start.character));
    ranges.dedup();
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::ui::test_util::TestVault;

    fn fixture() -> TestVault {
        TestVault::new(&[
            (
                "A.md",
                "# A\n\nSee [[B]] and [[B#Heading]].\n\n## Section\n\nSelf [[A]] and [[Missing]] and [[B]].\n",
            ),
            ("B.md", "# B\n\n## Heading\n\ntext ^blk\n"),
            ("C.md", "Back to [[A]] and [[B#^blk]].\n"),
            (
                "D.md",
                "# D\n\n## Notes\n\nFirst [[C]].\n\n# Other\n\n## Notes\n\nSecond [[E]].\n",
            ),
            (
                "E.md",
                "Broken [[B#Old heading]] and [[B#^nope]].\n[[C]][[E]]\nA [wrapped\nlink](<C>) here.\n",
            ),
        ])
    }

    fn range(l1: u32, c1: u32, l2: u32, c2: u32) -> Range {
        Range::new(Position::new(l1, c1), Position::new(l2, c2))
    }

    fn prep(tv: &TestVault, rel: &str, line: u32, ch: u32) -> Vec<CallHierarchyItem> {
        prepare(&tv.ctx(), &tv.path(rel), Position::new(line, ch)).unwrap()
    }

    #[test]
    fn prepare_file_heading_and_link() {
        let tv = fixture();
        // Plain text -> the note itself, spanning the whole file.
        let items = prep(&tv, "A.md", 2, 1);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "A");
        assert_eq!(items[0].kind, SymbolKind::FILE);
        assert_eq!(items[0].detail.as_deref(), Some("A.md"));
        assert_eq!(items[0].range, range(0, 0, 7, 0));
        assert_eq!(items[0].selection_range, range(0, 0, 0, 0));
        assert_eq!(items[0].data, Some(serde_json::json!({"kind": "file"})));

        // On a heading -> the heading section.
        let items = prep(&tv, "A.md", 4, 4);
        assert_eq!(items[0].name, "Section");
        assert_eq!(items[0].kind, SymbolKind::STRUCT);
        assert_eq!(items[0].detail.as_deref(), Some("A#Section"));
        assert_eq!(items[0].range, range(4, 0, 7, 0));
        assert_eq!(items[0].selection_range, range(4, 0, 4, 10));
        assert_eq!(
            items[0].data,
            Some(serde_json::json!({"kind": "heading", "name": "Section", "occurrence": 0}))
        );

        // On a heading link -> its target heading in B.
        let items = prep(&tv, "A.md", 2, 20);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "Heading");
        assert!(items[0].uri.path().ends_with("B.md"));

        // On a block -> the block.
        let items = prep(&tv, "B.md", 4, 7);
        assert_eq!(items[0].name, "^blk");
        assert_eq!(items[0].kind, SymbolKind::KEY);
        assert_eq!(items[0].detail.as_deref(), Some("B#^blk"));
        assert_eq!(items[0].range, range(4, 5, 4, 9));
        assert_eq!(items[0].selection_range, items[0].range);

        // On an unresolved link -> nothing.
        assert!(prep(&tv, "A.md", 6, 22).is_empty());
    }

    #[test]
    fn heading_range_takes_trailing_whitespace_like_main() {
        let tv = TestVault::new(&[("a.md", "# Title  \nbody\n")]);
        let item = prep(&tv, "a.md", 0, 2).remove(0);
        assert_eq!(item.selection_range, range(0, 0, 0, 9));
        assert_eq!(item.range, range(0, 0, 2, 0));
    }

    #[test]
    fn outgoing_from_file_and_section() {
        let tv = fixture();
        let file_item = prep(&tv, "A.md", 0, 0).remove(0);
        assert_eq!(file_item.name, "A");
        let calls = outgoing(&tv.ctx(), &file_item).unwrap();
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
        let section = prep(&tv, "A.md", 4, 4).remove(0);
        let calls = outgoing(&tv.ctx(), &section).unwrap();
        let names = calls.iter().map(|c| c.to.name.as_str()).collect::<Vec<_>>();
        assert_eq!(names, vec!["A", "B"]);
        assert_eq!(calls[1].from_ranges, vec![range(6, 31, 6, 36)]);
    }

    #[test]
    fn incoming_to_file_heading_and_block() {
        let tv = fixture();
        let ctx = tv.ctx();

        // A: from C and from its own self link.
        let a_item = prep(&tv, "A.md", 2, 1).remove(0);
        let calls = incoming(&ctx, &a_item).unwrap();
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
        let b_item = prep(&tv, "B.md", 3, 0).remove(0);
        assert_eq!(b_item.name, "B");
        let calls = incoming(&ctx, &b_item).unwrap();
        let summary = calls
            .iter()
            .map(|c| (c.from.name.as_str(), c.from_ranges.len()))
            .collect::<Vec<_>>();
        assert_eq!(summary, vec![("A", 3), ("C", 1)]);

        // B#Heading: only the heading link.
        let heading = prep(&tv, "B.md", 2, 4).remove(0);
        assert_eq!(heading.name, "Heading");
        let calls = incoming(&ctx, &heading).unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].from.name, "A");
        assert_eq!(calls[0].from_ranges, vec![range(2, 14, 2, 27)]);

        // B#^blk: only C.
        let block = prep(&tv, "B.md", 4, 7).remove(0);
        assert_eq!(block.name, "^blk");
        let calls = incoming(&ctx, &block).unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].from.name, "C");
    }

    #[test]
    fn repeated_headings_are_distinct_items() {
        let tv = fixture();
        let first = prep(&tv, "D.md", 2, 4).remove(0);
        let second = prep(&tv, "D.md", 8, 4).remove(0);
        assert_eq!(first.name, "Notes");
        assert_eq!(second.name, "Notes");
        assert_eq!(first.selection_range.start.line, 2);
        assert_eq!(second.selection_range.start.line, 8);
        // The first section ends before "# Other".
        assert_eq!(first.range, range(2, 0, 5, 0));

        let names = |item| {
            outgoing(&tv.ctx(), item)
                .unwrap()
                .into_iter()
                .map(|c| c.to.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&first), vec!["C"]);
        assert_eq!(names(&second), vec!["E"]);
    }

    #[test]
    fn link_lookup_is_half_open_and_spans_lines() {
        let tv = fixture();
        // "[[C]][[E]]": the first character of the second link selects E, not C.
        let items = prep(&tv, "E.md", 1, 5);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "E");
        assert_eq!(prep(&tv, "E.md", 1, 4)[0].name, "C");

        // A Markdown link wrapped over two lines, cursor on either line.
        for (l, c) in [(2, 5), (3, 2)] {
            let items = prep(&tv, "E.md", l, c);
            assert_eq!(items.len(), 1, "{l}:{c}");
            assert_eq!(items[0].name, "C", "{l}:{c}");
        }
    }

    #[test]
    fn links_to_missing_headings_or_blocks_are_not_backlinks() {
        let tv = fixture();
        let b_item = prep(&tv, "B.md", 3, 0).remove(0);
        let sources = incoming(&tv.ctx(), &b_item)
            .unwrap()
            .into_iter()
            .map(|c| c.from.name)
            .collect::<Vec<_>>();
        // E only links to B#Old heading and B#^nope, which do not exist.
        assert_eq!(sources, vec!["A", "C"]);

        let e_item = prep(&tv, "E.md", 0, 0).remove(0);
        let targets = outgoing(&tv.ctx(), &e_item)
            .unwrap()
            .into_iter()
            .map(|c| c.to.name)
            .collect::<Vec<_>>();
        assert_eq!(targets, vec!["C", "E"]);
    }

    #[test]
    fn items_without_data_or_for_deleted_targets() {
        let tv = fixture();
        let mut item = prep(&tv, "C.md", 0, 0).remove(0);
        // No data: the note.
        item.data = None;
        assert_eq!(outgoing(&tv.ctx(), &item).unwrap().len(), 2);
        // A heading that no longer exists: no result.
        item.data = Some(serde_json::json!({"kind": "heading", "name": "Gone"}));
        assert!(outgoing(&tv.ctx(), &item).is_none());
        assert!(incoming(&tv.ctx(), &item).is_none());
    }
}

//! Parser output: everything the index keeps about one file. This is the contract between
//! `parse` (producer) and `index`/`query`/`features` (consumers). See REWRITE.md "Data model".
//!
//! All ranges are LSP ranges with char columns (see `text.rs`).

use std::sync::Arc;

use tower_lsp::lsp_types::Range;

use crate::text::LineIndex;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedDoc {
    pub text: Arc<str>,
    pub lines: LineIndex,
    /// ATX headings in document order (outside code). Level 1..=6.
    pub headings: Vec<Heading>,
    /// `^id` block identifiers at the end of a block line.
    pub block_ids: Vec<BlockId>,
    /// Tag occurrences usable as targets: body tags (`#tag`) and frontmatter tags, in that
    /// order (body first, then frontmatter), each in document order.
    pub tags: Vec<TagDef>,
    /// Footnote definitions `[^1]: text`.
    pub footnotes: Vec<FootnoteDef>,
    /// Link reference definitions `[label]: url "title"` (may span lines, CommonMark 4.7).
    pub link_ref_defs: Vec<LinkRefDef>,
    /// Every reference in the file. Order: wikilinks, md links, body tags, footnote refs,
    /// link refs, then frontmatter tags (each group in document order) -- `main`'s order.
    pub references: Vec<Reference>,
    pub metadata: Option<Metadata>,
    /// Fenced code blocks and inline code spans (ranges cover the fences/backticks).
    /// Sorted by start. Used for "cursor in code" checks.
    pub code_ranges: Vec<Range>,
}

impl ParsedDoc {
    /// Line `line` including trailing newline (`main`'s `select_line`).
    pub fn line_with_eol(&self, line: usize) -> Option<&str> {
        self.lines.line_with_eol(&self.text, line)
    }
    /// Line `line` without trailing newline.
    pub fn line(&self, line: usize) -> Option<&str> {
        self.lines.line(&self.text, line)
    }
    pub fn len_lines(&self) -> usize {
        self.lines.len_lines()
    }
    pub fn in_code(&self, pos: tower_lsp::lsp_types::Position) -> bool {
        self.code_ranges
            .iter()
            .any(|r| crate::text::range_contains(r, pos))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    /// Heading text, trimmed, without the `#` run or a closing `#` sequence... NOTE: `main`
    /// kept closing hashes verbatim (`# a #` -> "a #"); keep that for parity.
    pub text: String,
    pub level: u8,
    /// From the first `#` to the end of the heading text (trailing whitespace excluded).
    pub range: Range,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockId {
    /// Identifier without `^`.
    pub index: String,
    /// Covers `^index`.
    pub range: Range,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagDef {
    /// Tag name without `#` (may contain `/`).
    pub name: String,
    /// Body tags: covers `#name`. Frontmatter tags: covers the name in the YAML.
    pub range: Range,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FootnoteDef {
    /// Index including `^`, e.g. `^1`.
    pub index: String,
    /// Definition text after `:`, left-trimmed.
    pub text: String,
    /// Covers `[^1]: text`.
    pub range: Range,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkRefDef {
    /// Label as written (inside the brackets).
    pub label: String,
    pub url: String,
    pub title: Option<String>,
    /// From the opening `[` to the end of the definition (may span lines).
    pub range: Range,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RefKind {
    WikiFile,
    WikiHeading,
    WikiBlock,
    MdFile,
    MdHeading,
    MdBlock,
    Tag,
    Footnote,
    LinkRef,
}

impl RefKind {
    pub fn is_link(self) -> bool {
        !matches!(self, RefKind::Tag | RefKind::Footnote | RefKind::LinkRef)
    }
    pub fn is_wiki(self) -> bool {
        matches!(
            self,
            RefKind::WikiFile | RefKind::WikiHeading | RefKind::WikiBlock
        )
    }
    pub fn is_md(self) -> bool {
        matches!(
            self,
            RefKind::MdFile | RefKind::MdHeading | RefKind::MdBlock
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    pub kind: RefKind,
    /// `main`'s `reference_text`: `file`, `file#Heading`, `file#^id`, `#tag`, `^1`, `label`.
    pub text: String,
    /// File part of a link (url-decoded, `.md` stripped; the current file's stem if the link
    /// had none). Empty for tags/footnotes/link refs.
    pub file: String,
    /// Heading text or block id (no `^`) for heading/block links.
    pub infile: Option<String>,
    /// Display text (`[[a|display]]`, `[display](a)`).
    pub display: Option<String>,
    /// Whole reference: `[[...]]`, `[..](..)`, `#tag`, `[^1]`, `[label]`.
    pub range: Range,
    /// Immediately preceded by `!` (embed / transclusion).
    pub embed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Metadata {
    pub aliases: Vec<String>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ParseOptions {
    pub references_in_codeblocks: bool,
    pub tags_in_codeblocks: bool,
    /// Only the first N lines of each file are parsed (`max_indexed_lines`; 0 = all lines).
    pub max_indexed_lines: usize,
}

impl ParseOptions {
    pub fn from_settings(s: &crate::config::Settings) -> ParseOptions {
        ParseOptions {
            references_in_codeblocks: s.references_in_codeblocks,
            tags_in_codeblocks: s.tags_in_codeblocks,
            max_indexed_lines: s.max_indexed_lines,
        }
    }
}

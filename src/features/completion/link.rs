//! Markdown-link and wikilink completion, including alias and daily-note completions
//! (`main`'s link_completer.rs).

use std::fmt::Write as _;
use std::hash::BuildHasher as _;
use std::path::Path;
use std::sync::{Arc, LazyLock};
use std::time::SystemTime;

use chrono::{Duration, NaiveDate};
use nucleo_matcher::pattern::Pattern;
use nucleo_matcher::{Matcher, Utf32Str};
use rayon::prelude::*;
use regex::Regex;
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use tower_lsp::lsp_types::{
    CompletionItem, CompletionItemKind, CompletionItemLabelDetails, CompletionTextEdit,
    Documentation, InsertTextFormat, Position, Range, TextEdit,
};

use super::matcher::{self, score_sort_text, TopK};
use super::{cache, char_col, Cx, MAX_ITEMS};
use crate::index::{link_key, FileId, RefLoc, Vault};
use crate::model::{RefKind, Reference};
use crate::query::{self, Target};

/// `main`'s `heading_to_slug`.
fn heading_to_slug(heading: &str) -> String {
    heading.replace(' ', "-")
}

#[derive(Debug, Clone)]
pub(super) enum PartialInfileRef {
    Heading(String),
    /// Without the `^`.
    Block(String),
}

impl PartialInfileRef {
    fn completion_string(&self) -> String {
        match self {
            PartialInfileRef::Heading(s) => s.clone(),
            PartialInfileRef::Block(s) => format!("^{s}"),
        }
    }
}

/// A partial `[display](path#infile` before the cursor.
pub(super) struct MdLink {
    display: String,
    /// The typed path, or the current file's stem when no path was typed.
    path: String,
    infile: Option<PartialInfileRef>,
    /// Char columns on the cursor line.
    full_range: (u32, u32),
}

/// A partial `[[text` before the cursor.
pub(super) struct WikiLink {
    cmp_text: String,
    /// Column of the second `[` of `[[`.
    index: u32,
}

pub(super) enum LinkCompleter<'l> {
    Md(&'l MdLink),
    Wiki(&'l WikiLink),
}

static PARTIAL_MDLINK_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\[(?<display>[^\[\]\(\)]*)\]\((?<path>[^\[\]\(\)\#]+)?(\#(?<infileref>[^\[\]\(\)]*))?$",
    )
    .unwrap()
});

impl MdLink {
    pub fn construct(cx: &Cx) -> Option<MdLink> {
        if !cx.ctx.settings.references_in_codeblocks && cx.in_code() {
            return None;
        }
        let ch = cx.ch();
        let to_cursor: String = cx.chars.get(0..ch)?.iter().collect();
        let caps = PARTIAL_MDLINK_REGEX.captures(&to_cursor)?;
        let full = caps.get(0)?;
        let display = caps.name("display")?;
        let reftext = caps.name("path");
        let infileref = caps.name("infileref");

        // `main` used `file_stem().expect(..)`; never panic on odd paths.
        let file_name = cx.path.file_stem()?.to_string_lossy().into_owned();

        let col = |b: usize| char_col(&to_cursor, b);
        let full_cols = (col(full.start()), col(full.end()));

        // The reference under the cursor, as parsed (main re-parsed the single line).
        let under_cursor = cx.doc.references.iter().find(|r| {
            r.range.start.line == cx.line
                && r.range.end.line == cx.line
                && r.range.start.character <= cx.character
                && r.range.end.character >= cx.character
        });
        let full_range = match under_cursor {
            Some(r) if r.kind.is_md() => (r.range.start.character, r.range.end.character),
            None if cx.chars.get(ch) == Some(&')') => (full_cols.0, full_cols.1 + 1),
            _ => full_cols,
        };

        let infile = infileref.map(|m| match m.as_str().strip_prefix('^') {
            Some(rest) => PartialInfileRef::Block(rest.to_string()),
            None => PartialInfileRef::Heading(m.as_str().to_string()),
        });

        Some(MdLink {
            display: display.as_str().to_string(),
            path: reftext.map_or(file_name, |m| m.as_str().to_string()),
            infile,
            full_range,
        })
    }

    fn completion_filter_text(&self, params: &str) -> String {
        // If the user typed .md in the path, include it in the filter text so the
        // editor's client-side filtering matches the typed prefix (without doubling it).
        let adjusted = if self.path.ends_with(".md") {
            let file_part = params.split_once('#').map_or(params, |(f, _)| f);
            if file_part.ends_with(".md") {
                params.to_string()
            } else if let Some(hash) = params.find('#') {
                format!("{}.md{}", &params[..hash], &params[hash..])
            } else {
                format!("{params}.md")
            }
        } else {
            params.to_string()
        };
        format!("[{}]({}", self.display, adjusted)
    }
}

impl WikiLink {
    pub fn construct(cx: &Cx) -> Option<WikiLink> {
        if !cx.ctx.settings.references_in_codeblocks && cx.in_code() {
            return None;
        }
        let chars = &cx.chars;
        let ch = cx.ch();
        if chars.is_empty() {
            return None;
        }
        // Characters up to and including the cursor column.
        let upto = chars.get(0..=ch.min(chars.len() - 1))?;
        let index = (1..upto.len())
            .rev()
            .find(|&i| upto[i - 1] == '[' && upto[i] == '[')?;
        if chars.get(index..ch)?.contains(&']') {
            return None;
        }
        let cmp_text: String = chars.get(index + 1..ch)?.iter().collect();
        Some(WikiLink {
            cmp_text,
            index: index as u32,
        })
    }

    /// End column of the text edit: the cursor, extended over up to two `]` that directly
    /// follow it (auto-paired brackets), so they are replaced rather than duplicated.
    /// `main` always used `min(chars_in_line - 1, cursor + 2)`: that swallowed two chars of
    /// ordinary text after the cursor, and at the end of a file without a trailing newline it
    /// ended before the cursor or covered only one of the `]]`.
    fn edit_end(&self, cx: &Cx) -> u32 {
        let ch = cx.ch();
        let closing = cx
            .chars
            .iter()
            .skip(ch)
            .take(2)
            .take_while(|&&c| c == ']')
            .count();
        cx.character + closing as u32
    }
}

impl LinkCompleter<'_> {
    pub fn entered_refname(&self) -> String {
        match self {
            LinkCompleter::Md(md) => format!(
                "{}{}",
                md.path,
                md.infile
                    .as_ref()
                    .map(|i| i.completion_string())
                    .unwrap_or_default()
            ),
            LinkCompleter::Wiki(w) => w.cmp_text.clone(),
        }
    }

    /// Client-side filter text for an item whose match string / refname is `params`.
    pub fn completion_filter_text(&self, params: &str) -> String {
        match self {
            LinkCompleter::Md(md) => md.completion_filter_text(params),
            LinkCompleter::Wiki(_) => params.to_string(),
        }
    }

    pub fn completion_text_edit(
        &self,
        cx: &Cx,
        display: Option<&str>,
        refname: &str,
    ) -> CompletionTextEdit {
        let settings = cx.ctx.settings;
        match self {
            LinkCompleter::Md(md) => {
                let ext = if settings.include_md_extension_md_link {
                    ".md"
                } else {
                    ""
                };
                let format_link = |name: &str, suffix: &str| {
                    if name.contains(' ') || suffix.contains(' ') {
                        format!("<{name}{ext}{suffix}>")
                    } else {
                        format!("{name}{ext}{suffix}")
                    }
                };
                let split = refname.find("#^").or_else(|| refname.find('#'));
                let link_ref_text = match split {
                    Some(pos) => {
                        let (name, suffix) = refname.split_at(pos);
                        if settings.link_filenames_only {
                            format_link(name, "")
                        } else {
                            format_link(name, suffix)
                        }
                    }
                    None => format_link(refname, ""),
                };
                CompletionTextEdit::Edit(TextEdit {
                    range: Range {
                        start: Position::new(cx.line, md.full_range.0),
                        end: Position::new(cx.line, md.full_range.1),
                    },
                    new_text: format!("[{}]({})", display.unwrap_or(""), link_ref_text),
                })
            }
            LinkCompleter::Wiki(w) => {
                // `link_filenames_only` for wikilinks is applied by the caller (headings
                // become `[[File|Heading]]`; block links keep `#^id`).
                let formatted = if settings.include_md_extension_wikilink {
                    match refname.find('#') {
                        Some(pos) => {
                            let (file, heading) = refname.split_at(pos);
                            format!("{file}.md{heading}")
                        }
                        None => format!("{refname}.md"),
                    }
                } else {
                    refname.to_string()
                };
                CompletionTextEdit::Edit(TextEdit {
                    range: Range {
                        start: Position::new(cx.line, w.index + 1),
                        end: Position::new(cx.line, w.edit_end(cx)),
                    },
                    new_text: format!(
                        "{}{}]]${{2:}}",
                        formatted,
                        display.map(|d| format!("|{d}")).unwrap_or_default()
                    ),
                })
            }
        }
    }
}

/// One link candidate (`main`'s `LinkCompletion`).
#[derive(Debug, Clone)]
enum LinkCompletion {
    File {
        file: FileId,
        match_string: String,
    },
    Alias {
        file: FileId,
        filename: String,
        alias: String,
    },
    Heading {
        file: FileId,
        idx: usize,
        match_string: String,
    },
    Block {
        target: Target,
        match_string: String,
    },
    Unresolved {
        target: Target,
        match_string: String,
        /// Everything after `#`, including `^` for blocks.
        infile_ref: Option<String>,
    },
    DailyNote(DailyNote),
}

#[derive(Debug, Clone)]
struct DailyNote {
    match_string: String,
    ref_name: String,
    target: Option<Target>,
}

fn file_stem(cx: &Cx, file: FileId) -> Option<String> {
    Some(cx.ctx.vault.path(file)?.file_stem()?.to_str()?.to_string())
}

/// `main`'s `relative_date_string`: the relative name shared with the date commands (#420).
fn relative_date_string(date: NaiveDate) -> Option<String> {
    crate::daily::relative_name(chrono::Local::now().date_naive(), date)
}

/// `date.format(fmt).to_string()` without panicking on an invalid format string.
fn format_date(date: NaiveDate, fmt: &str) -> Option<String> {
    let mut s = String::new();
    write!(s, "{}", date.format(fmt)).ok()?;
    Some(s)
}

impl DailyNote {
    fn relative_name(&self, cx: &Cx) -> Option<String> {
        // Daily notes are linked by name; the format may also hold folders (#541).
        let date =
            NaiveDate::parse_from_str(&self.ref_name, cx.ctx.settings.daily_note_name_format())
                .ok()?;
        relative_date_string(date)
    }

    fn from_target(cx: &Cx, target: &Target) -> Option<DailyNote> {
        let filename = match target {
            Target::File(f) => cx.ctx.vault.path(*f)?.file_name()?.to_str()?.to_string(),
            // `main` pushed the text onto the root and took the file name.
            Target::UnresolvedFile { text } => Path::new(text).file_name()?.to_str()?.to_string(),
            _ => return None,
        };
        let filename = filename.replace(".md", "");
        let date =
            NaiveDate::parse_from_str(&filename, cx.ctx.settings.daily_note_name_format()).ok()?;
        let relative = relative_date_string(date)?;
        Some(DailyNote {
            match_string: format!("{relative}: {filename}"),
            ref_name: filename,
            target: Some(target.clone()),
        })
    }

    fn from_date(cx: &Cx, date: NaiveDate) -> Option<DailyNote> {
        let ref_name = format_date(date, cx.ctx.settings.daily_note_name_format())?;
        let match_string = format!("{}: {}", relative_date_string(date)?, ref_name);
        Some(DailyNote {
            match_string,
            ref_name,
            target: None,
        })
    }

    fn target(&self) -> Target {
        self.target
            .clone()
            .unwrap_or_else(|| Target::UnresolvedFile {
                text: self.ref_name.clone(),
            })
    }
}

impl LinkCompletion {
    fn new(cx: &Cx, target: &Target) -> Vec<LinkCompletion> {
        if let Some(daily) = DailyNote::from_target(cx, target) {
            return vec![LinkCompletion::DailyNote(daily)];
        }
        let vault = cx.ctx.vault;
        match target {
            Target::File(f) => {
                let Some(stem) = file_stem(cx, *f) else {
                    return vec![];
                };
                let aliases = vault
                    .doc(*f)
                    .and_then(|d| d.metadata.as_ref())
                    .map(|m| m.aliases.as_slice())
                    .unwrap_or(&[]);
                let mut out = Vec::with_capacity(1 + aliases.len());
                out.push(LinkCompletion::File {
                    file: *f,
                    match_string: stem.clone(),
                });
                out.extend(aliases.iter().map(|alias| LinkCompletion::Alias {
                    file: *f,
                    filename: stem.clone(),
                    alias: alias.clone(),
                }));
                out
            }
            Target::Heading(f, idx) => {
                let (Some(stem), Some(h)) = (
                    file_stem(cx, *f),
                    vault.doc(*f).and_then(|d| d.headings.get(*idx)),
                ) else {
                    return vec![];
                };
                let text = if cx.ctx.settings.heading_slug {
                    heading_to_slug(&h.text)
                } else {
                    h.text.clone()
                };
                vec![LinkCompletion::Heading {
                    file: *f,
                    idx: *idx,
                    match_string: format!("{stem}#{text}"),
                }]
            }
            Target::Block(f, idx) => {
                let (Some(stem), Some(b)) = (
                    file_stem(cx, *f),
                    vault.doc(*f).and_then(|d| d.block_ids.get(*idx)),
                ) else {
                    return vec![];
                };
                vec![LinkCompletion::Block {
                    target: target.clone(),
                    match_string: format!("{stem}#^{}", b.index),
                }]
            }
            Target::UnresolvedFile { text } => vec![LinkCompletion::Unresolved {
                target: target.clone(),
                match_string: text.clone(),
                infile_ref: None,
            }],
            Target::UnresolvedHeading { file, heading } => vec![LinkCompletion::Unresolved {
                target: target.clone(),
                match_string: format!("{file}#{heading}"),
                infile_ref: Some(heading.clone()),
            }],
            Target::UnresolvedBlock { file, index } => vec![LinkCompletion::Unresolved {
                target: target.clone(),
                match_string: format!("{file}#^{index}"),
                infile_ref: Some(format!("^{index}")),
            }],
            _ => vec![],
        }
    }

    fn match_string(&self) -> &str {
        match self {
            LinkCompletion::File { match_string, .. }
            | LinkCompletion::Heading { match_string, .. }
            | LinkCompletion::Block { match_string, .. }
            | LinkCompletion::Unresolved { match_string, .. }
            | LinkCompletion::DailyNote(DailyNote { match_string, .. }) => match_string,
            LinkCompletion::Alias { alias, .. } => alias,
        }
    }

    /// Refname inserted into the document.
    fn refname(&self) -> &str {
        match self {
            LinkCompletion::DailyNote(d) => &d.ref_name,
            LinkCompletion::File { match_string, .. }
            | LinkCompletion::Heading { match_string, .. }
            | LinkCompletion::Block { match_string, .. }
            | LinkCompletion::Unresolved { match_string, .. } => match_string,
            LinkCompletion::Alias { filename, .. } => filename,
        }
    }

    fn target(&self) -> Target {
        match self {
            LinkCompletion::File { file, .. } | LinkCompletion::Alias { file, .. } => {
                Target::File(*file)
            }
            LinkCompletion::Heading { file, idx, .. } => Target::Heading(*file, *idx),
            LinkCompletion::Block { target, .. } | LinkCompletion::Unresolved { target, .. } => {
                target.clone()
            }
            LinkCompletion::DailyNote(d) => d.target(),
        }
    }

    fn is_heading(target: &Target) -> bool {
        matches!(
            target,
            Target::Heading(..) | Target::UnresolvedHeading { .. }
        )
    }

    /// Build the item. `sort_text` is set by the caller.
    fn item(&self, cx: &Cx, lc: &LinkCompleter) -> CompletionItem {
        let refname = self.refname();
        let match_string = self.match_string();

        let (text_edit, filter_text) = match lc {
            LinkCompleter::Md(md) => {
                let link_display_text: Option<String> = match self {
                    LinkCompletion::File { .. } | LinkCompletion::Block { .. } => None,
                    LinkCompletion::Alias { alias, .. } => Some(alias.clone()),
                    LinkCompletion::DailyNote(d) => d.relative_name(cx),
                    LinkCompletion::Heading { file, idx, .. } => cx
                        .ctx
                        .vault
                        .doc(*file)
                        .and_then(|d| d.headings.get(*idx))
                        .map(|h| h.text.clone()),
                    LinkCompletion::Unresolved { infile_ref, .. } => infile_ref.clone(),
                };
                let display: String = match (md.display.as_str(), link_display_text) {
                    ("", Some(infile)) => infile,
                    // The first heading of the file, if possible.
                    ("", None) if cx.ctx.settings.title_headings => match self {
                        LinkCompletion::File { file, .. } => cx
                            .ctx
                            .vault
                            .doc(*file)
                            .and_then(|d| d.headings.first())
                            .map(|h| h.text.clone())
                            .unwrap_or_default(),
                        LinkCompletion::Alias { alias, .. } => alias.clone(),
                        _ => String::new(),
                    },
                    (display, _) => display.to_string(),
                };
                let display = format!("${{1:{display}}}");
                (
                    lc.completion_text_edit(cx, Some(&display), refname),
                    lc.completion_filter_text(match_string),
                )
            }
            LinkCompleter::Wiki(_) => {
                let mut refname = refname;
                let display = match self {
                    LinkCompletion::Alias { alias, .. } => Some(format!("${{1:{alias}}}")),
                    // `link_filenames_only`: complete by heading but link the file, keeping
                    // the heading as display text (as markdown links do).
                    LinkCompletion::Heading { file, idx, .. }
                        if cx.ctx.settings.link_filenames_only =>
                    {
                        if let Some(pos) = refname.find('#') {
                            refname = &refname[..pos];
                        }
                        cx.ctx
                            .vault
                            .doc(*file)
                            .and_then(|d| d.headings.get(*idx))
                            .map(|h| format!("${{1:{}}}", h.text))
                    }
                    _ => None,
                };
                (
                    lc.completion_text_edit(cx, display.as_deref(), refname),
                    lc.completion_filter_text(match_string),
                )
            }
        };

        let entered = lc.entered_refname();
        CompletionItem {
            label: match_string.to_string(),
            kind: Some(match self {
                LinkCompletion::File { .. } => CompletionItemKind::FILE,
                LinkCompletion::Heading { .. } | LinkCompletion::Block { .. } => {
                    CompletionItemKind::REFERENCE
                }
                LinkCompletion::Unresolved { .. } => CompletionItemKind::KEYWORD,
                LinkCompletion::Alias { .. } => CompletionItemKind::ENUM,
                LinkCompletion::DailyNote(_) => CompletionItemKind::EVENT,
            }),
            label_details: match self {
                LinkCompletion::Unresolved { .. } => Some(CompletionItemLabelDetails {
                    description: Some("Unresolved".into()),
                    detail: None,
                }),
                LinkCompletion::Alias { filename, .. } => Some(CompletionItemLabelDetails {
                    description: Some(format!("Alias: {filename}")),
                    detail: None,
                }),
                _ => None,
            },
            text_edit: Some(text_edit),
            preselect: Some(match self {
                LinkCompletion::DailyNote(d) => d.relative_name(cx) == Some(entered),
                other => other.refname() == entered,
            }),
            filter_text: Some(filter_text),
            documentation: super::super::ui::preview_target(cx.ctx, &self.target())
                .map(Documentation::MarkupContent),
            insert_text_format: Some(InsertTextFormat::SNIPPET),
            ..Default::default()
        }
    }
}

/// Settings and date the link candidates depend on (the cache key).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LinkKey {
    heading_slug: bool,
    heading_completions: bool,
    dailynote: String,
    today: NaiveDate,
}

impl LinkKey {
    fn of(cx: &Cx) -> LinkKey {
        let s = cx.ctx.settings;
        LinkKey {
            heading_slug: s.heading_slug,
            heading_completions: s.heading_completions,
            dailynote: s.dailynote.clone(),
            today: chrono::Local::now().date_naive(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CandKind {
    File,
    Alias,
    DailyNote,
    Heading,
    Block,
}

/// Which `LinkCompletion` a cached candidate is: `LinkCompletion::new(target)[sub]`.
#[derive(Debug, Clone, Copy)]
struct CandRef {
    kind: CandKind,
    /// Heading / block index (0 for the file).
    idx: u32,
    sub: u32,
}

/// The link candidates of one file, in `main`'s order (`LinkCompletion::new` over the file's
/// targets as `all_targets` lists them: file, headings, blocks), with their match strings
/// packed into one buffer.
pub(super) struct FileCands {
    stem: Option<String>,
    /// The daily note's refname, when the file itself is a daily note candidate.
    daily_ref: Option<String>,
    strs: String,
    /// End offset of each match string in `strs`.
    ends: Vec<u32>,
    refs: Vec<CandRef>,
}

impl FileCands {
    fn build(cx: &Cx, file: FileId) -> FileCands {
        let mut fc = FileCands {
            stem: file_stem(cx, file),
            daily_ref: None,
            strs: String::new(),
            ends: Vec::new(),
            refs: Vec::new(),
        };
        let Some(doc) = cx.ctx.vault.doc(file) else {
            return fc;
        };
        let headings = if cx.ctx.settings.heading_completions {
            doc.headings.len()
        } else {
            0
        };
        let targets = std::iter::once((Target::File(file), 0))
            .chain((0..headings).map(|i| (Target::Heading(file, i), i)))
            .chain((0..doc.block_ids.len()).map(|i| (Target::Block(file, i), i)));
        for (target, idx) in targets {
            for (sub, c) in LinkCompletion::new(cx, &target).into_iter().enumerate() {
                let kind = match &c {
                    LinkCompletion::File { .. } => CandKind::File,
                    LinkCompletion::Alias { .. } => CandKind::Alias,
                    LinkCompletion::DailyNote(d) => {
                        fc.daily_ref = Some(d.ref_name.clone());
                        CandKind::DailyNote
                    }
                    LinkCompletion::Heading { .. } => CandKind::Heading,
                    LinkCompletion::Block { .. } => CandKind::Block,
                    LinkCompletion::Unresolved { .. } => continue,
                };
                fc.strs.push_str(c.match_string());
                fc.ends.push(fc.strs.len() as u32);
                fc.refs.push(CandRef {
                    kind,
                    idx: idx as u32,
                    sub: sub as u32,
                });
            }
        }
        fc.strs.shrink_to_fit();
        fc
    }

    fn strs(&self) -> impl Iterator<Item = &str> {
        let mut start = 0;
        self.ends.iter().map(move |&end| {
            let s = &self.strs[start..end as usize];
            start = end as usize;
            s
        })
    }

    /// Is `refname` the refname of one of the candidates?
    fn has_refname(&self, refname: &str) -> bool {
        if self.daily_ref.as_deref() == Some(refname) {
            return true;
        }
        // Every other refname is the stem or starts with it (`stem#..`).
        let Some(stem) = self.stem.as_deref() else {
            return false;
        };
        if !refname.starts_with(stem) {
            return false;
        }
        self.strs().zip(&self.refs).any(|(s, r)| match r.kind {
            CandKind::Alias => stem == refname,
            CandKind::DailyNote => false,
            _ => s == refname,
        })
    }

    /// The candidate itself.
    fn completion(&self, cx: &Cx, file: FileId, i: usize) -> Option<LinkCompletion> {
        let r = self.refs.get(i)?;
        let target = match r.kind {
            CandKind::File | CandKind::Alias | CandKind::DailyNote => Target::File(file),
            CandKind::Heading => Target::Heading(file, r.idx as usize),
            CandKind::Block => Target::Block(file, r.idx as usize),
        };
        LinkCompletion::new(cx, &target)
            .into_iter()
            .nth(r.sub as usize)
    }
}

/// One unresolved target (the tail of `all_targets`) and its candidate.
#[derive(Clone)]
pub(super) struct UnresolvedCand {
    /// Hash of `key` (filtering by key without touching the string).
    key_hash: u64,
    /// The link text it was made from (the sort key of the unresolved targets).
    text: String,
    /// The first link with this text (the tie-break of the sort).
    loc: RefLoc,
    /// The link key of that link (the index's group).
    key: String,
    target: Target,
    /// None when headings are not offered.
    completion: Option<LinkCompletion>,
}

impl UnresolvedCand {
    /// Would `reference` (the first link with this text) give the same target?
    fn same_target(&self, r: &Reference) -> bool {
        match (&self.target, r.kind) {
            (Target::UnresolvedFile { text }, RefKind::WikiFile | RefKind::MdFile) => {
                *text == r.text
            }
            (
                Target::UnresolvedHeading { file, heading: x },
                RefKind::WikiHeading | RefKind::MdHeading,
            )
            | (Target::UnresolvedBlock { file, index: x }, RefKind::WikiBlock | RefKind::MdBlock) => {
                *file == r.file && x.as_str() == r.infile.as_deref().unwrap_or("")
            }
            _ => false,
        }
    }
}

/// A daily note for a date around today (`main` appended them after the targets).
struct DayCand {
    completion: LinkCompletion,
    /// Some file candidate has this refname (then the day is dropped).
    in_files: bool,
    /// Indices into `LinkSnap::unresolved` of the candidates with this refname (the day is
    /// dropped unless the only one is excluded by the request).
    in_unresolved: Vec<u32>,
}

/// Every link candidate of the vault (`main`'s `link_completions`, before the per-request
/// exclusion of a lone unresolved link under the cursor): file candidates in path order,
/// then the unresolved targets, then the daily notes for the week around today.
pub(super) struct LinkSnap {
    files: Vec<(FileId, Arc<FileCands>)>,
    unresolved: Arc<Vec<UnresolvedCand>>,
    days: Vec<DayCand>,
}

/// The unresolved link texts of one link key (`Vault::unresolved_link_texts` restricted to
/// one of its groups): the first link of each distinct text that doesn't resolve.
fn unresolved_in_group(vault: &Vault, key: &str) -> Vec<RefLoc> {
    let mut first: HashMap<&str, RefLoc> = HashMap::default();
    for &l in vault.link_refs_by_key(key) {
        let Some(r) = vault.reference(l) else {
            continue;
        };
        first
            .entry(r.text.as_str())
            .and_modify(|f| *f = (*f).min(l))
            .or_insert(l);
    }
    first
        .into_iter()
        .filter(|(t, _)| !vault.is_resolved_name(t))
        .map(|(_, l)| l)
        .collect()
}

fn key_hash(key: &str) -> u64 {
    rustc_hash::FxBuildHasher.hash_one(key)
}

/// Candidates for the unresolved link texts `locs` (first links), reusing the entries of
/// `prev` (sorted by text) whose text and target are unchanged.
fn build_unresolved(cx: &Cx, locs: Vec<RefLoc>, prev: &[UnresolvedCand]) -> Vec<UnresolvedCand> {
    let vault = cx.ctx.vault;
    let heading_completions = cx.ctx.settings.heading_completions;
    locs.into_par_iter()
        .with_min_len(64)
        .filter_map(|loc| {
            let r = vault.reference(loc)?;
            let key = link_key(&r.file);
            let start = prev.partition_point(|p| p.text.as_str() < r.text.as_str());
            let reused = prev[start..]
                .iter()
                .take_while(|p| p.text == r.text)
                .find(|p| p.same_target(r));
            let (target, completion) = match reused {
                Some(p) => (p.target.clone(), p.completion.clone()),
                None => {
                    let target = query::unresolved_target_for(r)?;
                    let completion = (heading_completions || !LinkCompletion::is_heading(&target))
                        .then(|| LinkCompletion::new(cx, &target).into_iter().next())
                        .flatten();
                    (target, completion)
                }
            };
            Some(UnresolvedCand {
                key_hash: key_hash(&key),
                text: r.text.clone(),
                loc,
                key,
                target,
                completion,
            })
        })
        .collect()
}

/// Bring `list` (`query::unresolved_targets` as candidates, in its order: by text, then first
/// link) up to date. `dirty`: the link keys whose texts may have changed since it was built
/// (None: rebuild). Only the groups of those keys are recomputed and spliced in.
fn update_unresolved(cx: &Cx, list: &mut Vec<UnresolvedCand>, dirty: Option<&HashSet<String>>) {
    let vault = cx.ctx.vault;
    match dirty {
        None => {
            let prev = std::mem::take(list);
            *list = build_unresolved(cx, vault.unresolved_link_texts(), &prev);
        }
        Some(keys) if keys.is_empty() => {}
        Some(keys) => {
            let hashes: HashSet<u64> = keys.iter().map(|k| key_hash(k)).collect();
            let mut removed = Vec::new();
            let mut kept = Vec::with_capacity(list.len());
            for u in list.drain(..) {
                if hashes.contains(&u.key_hash) && keys.contains(&u.key) {
                    removed.push(u);
                } else {
                    kept.push(u);
                }
            }
            let locs: Vec<RefLoc> = keys
                .iter()
                .flat_map(|k| unresolved_in_group(vault, k))
                .collect();
            removed.sort_unstable_by(|a, b| a.text.cmp(&b.text));
            let mut fresh = build_unresolved(cx, locs, &removed);
            fresh.sort_unstable_by(|a, b| (a.text.as_str(), a.loc).cmp(&(b.text.as_str(), b.loc)));
            // Splice the fresh entries in at their sorted positions.
            let mut rest = kept.into_iter();
            let mut taken = 0;
            let positions: Vec<usize> = {
                let kept_view: &[UnresolvedCand] = rest.as_slice();
                fresh
                    .iter()
                    .map(|f| {
                        kept_view.partition_point(|k| {
                            (k.text.as_str(), k.loc) < (f.text.as_str(), f.loc)
                        })
                    })
                    .collect()
            };
            list.reserve(rest.len() + fresh.len());
            for (f, pos) in fresh.into_iter().zip(positions) {
                list.extend(rest.by_ref().take(pos - taken));
                taken = pos;
                list.push(f);
            }
            list.extend(rest);
        }
    }

    #[cfg(debug_assertions)]
    {
        let full: Vec<(&str, RefLoc)> = vault
            .unresolved_link_texts()
            .into_iter()
            .filter_map(|l| {
                let r = vault.reference(l)?;
                query::unresolved_target_for(r)?;
                Some((r.text.as_str(), l))
            })
            .collect();
        let got: Vec<(&str, RefLoc)> = list.iter().map(|u| (u.text.as_str(), u.loc)).collect();
        debug_assert_eq!(got, full, "incremental unresolved targets");
    }
}

fn link_snapshot(cx: &Cx) -> Arc<LinkSnap> {
    let vault = cx.ctx.vault;
    let mut st = cache::synced(vault);
    let key = LinkKey::of(cx);
    if st.link_key.as_ref() != Some(&key) {
        for slot in st.slots.iter_mut().flatten() {
            slot.link = None;
        }
        st.link = None;
        st.unresolved = None;
        st.unresolved_dirty = None;
        st.link_key = Some(key);
    }
    if let Some(snap) = &st.link {
        return snap.clone();
    }

    let missing: Vec<FileId> = st
        .slots
        .iter()
        .enumerate()
        .filter(|(_, s)| s.as_ref().is_some_and(|s| s.link.is_none()))
        .map(|(i, _)| FileId(i as u32))
        .collect();
    let built: Vec<(FileId, Arc<FileCands>)> = missing
        .par_iter()
        .map(|&f| (f, Arc::new(FileCands::build(cx, f))))
        .collect();
    for (f, fc) in built {
        if let Some(slot) = st.slots[f.0 as usize].as_mut() {
            slot.link = Some(fc);
        }
    }
    let files: Vec<(FileId, Arc<FileCands>)> = st
        .order
        .iter()
        .filter_map(|&f| {
            let fc = st.slots.get(f.0 as usize)?.as_ref()?.link.clone()?;
            (!fc.refs.is_empty()).then_some((f, fc))
        })
        .collect();

    // The last snapshot is gone (sync dropped it), so the list is normally not shared and is
    // updated in place.
    let dirty = st.unresolved_dirty.take();
    let unresolved = st.unresolved.get_or_insert_with(Default::default);
    update_unresolved(cx, Arc::make_mut(unresolved), dirty.as_ref());
    let unresolved = unresolved.clone();
    st.unresolved_dirty = Some(HashSet::default());

    let today = chrono::Local::now().date_naive();
    let mut days: Vec<DayCand> = (-8..=8)
        .filter_map(|i| today.checked_add_signed(Duration::try_days(i)?))
        .filter_map(|date| DailyNote::from_date(cx, date))
        .map(|d| DayCand {
            completion: LinkCompletion::DailyNote(d),
            in_files: false,
            in_unresolved: vec![],
        })
        .collect();
    // Days whose refname is a file candidate's (one pass, a bit per day).
    let in_files: u64 = files
        .par_iter()
        .map(|(_, fc)| {
            days.iter().enumerate().fold(0u64, |m, (i, d)| {
                m | (u64::from(fc.has_refname(d.completion.refname())) << i)
            })
        })
        .reduce(|| 0, |a, b| a | b);
    for (i, d) in days.iter_mut().enumerate() {
        d.in_files = in_files >> i & 1 == 1;
    }
    for (i, u) in unresolved.iter().enumerate() {
        let Some(c) = &u.completion else { continue };
        let refname = c.refname();
        for d in days.iter_mut() {
            if d.completion.refname() == refname {
                d.in_unresolved.push(i as u32);
            }
        }
    }

    let snap = Arc::new(LinkSnap {
        files,
        unresolved,
        days,
    });
    st.link = Some(snap.clone());
    snap
}

/// The folder of `file` from the vault root (`Limits` for `Limits/Pullback.md`), if any.
fn folder_of(vault: &Vault, file: FileId) -> Option<&str> {
    let rel = &vault.entry(file)?.rel;
    rel.rsplit_once('/')
        .map(|(folder, _)| folder)
        .filter(|f| !f.is_empty())
}

/// Folder-qualified typing (#80/#408) changes the match string (and so the refname) of file,
/// heading and block candidates to their path from the vault root.
fn is_qualifiable(kind: CandKind) -> bool {
    matches!(kind, CandKind::File | CandKind::Heading | CandKind::Block)
}

fn qualify(c: &mut LinkCompletion, folder: &str) {
    if let LinkCompletion::File { match_string, .. }
    | LinkCompletion::Heading { match_string, .. }
    | LinkCompletion::Block { match_string, .. } = c
    {
        *match_string = format!("{folder}/{match_string}");
    }
}

/// The best `MAX_ITEMS` link candidates for `filter` as `(candidate, sortText)`: exactly
/// `main`'s `fuzzy_match(filter, link_completions()).take(20)` (sorted by score, then match
/// string; equal strings keep candidate order), without building or sorting the full
/// candidate list. `qualified`: file, heading and block candidates are matched (and named)
/// by their path from the vault root.
fn ranked_completions(cx: &Cx, filter: &str, qualified: bool) -> Vec<(LinkCompletion, String)> {
    let vault = cx.ctx.vault;
    let snap = link_snapshot(cx);

    // A lone unresolved link under the cursor is not offered as its own completion.
    let single_unresolved_under_cursor = query::reference_at(vault, cx.file, cx.position())
        .and_then(|(_, reference)| query::unresolved_target_of_link(vault, cx.file, reference))
        .filter(|t| query::references_to(vault, t).len() == 1);
    let excluded: Option<u32> = single_unresolved_under_cursor.and_then(|t| {
        snap.unresolved
            .iter()
            .position(|u| u.target == t)
            .map(|i| i as u32)
    });
    let unresolved = |i: usize| -> Option<&LinkCompletion> {
        (Some(i as u32) != excluded).then_some(())?;
        snap.unresolved.get(i)?.completion.as_ref()
    };
    let day = |i: usize| -> Option<&LinkCompletion> {
        let d = snap.days.get(i)?;
        (!d.in_files && d.in_unresolved.iter().all(|t| Some(*t) == excluded))
            .then_some(&d.completion)
    };
    let folder = |f: FileId| qualified.then(|| folder_of(vault, f)).flatten();

    // Candidate index: (segment << 32) | position; segments are the files in order, then
    // the unresolved targets, then the days.
    let n_files = snap.files.len() as u64;
    let (seg_unresolved, seg_days) = (n_files, n_files + 1);
    let index = |seg: u64, i: usize| (seg << 32) | i as u64;

    // No atoms: every candidate matches with score 0 (then ordered by match string).
    let pattern = matcher::pattern(filter, &cx.ctx.settings.case_matching);
    let pattern = pattern.as_ref();
    fn score_of(
        pattern: Option<&Pattern>,
        m: &mut Matcher,
        buf: &mut Vec<char>,
        s: &str,
    ) -> Option<u32> {
        match pattern {
            Some(p) => p.score(Utf32Str::new(s, buf), m),
            None => Some(0),
        }
    }

    let files = snap
        .files
        .par_iter()
        .enumerate()
        .fold(
            || TopK::new(MAX_ITEMS),
            |mut top, (si, (f, fc))| {
                let folder = folder(*f);
                matcher::with_matcher(|m, buf| {
                    let mut qualified_buf = String::new();
                    for (i, (s, r)) in fc.strs().zip(&fc.refs).enumerate() {
                        match folder.filter(|_| is_qualifiable(r.kind)) {
                            Some(folder) => {
                                qualified_buf.clear();
                                qualified_buf.push_str(folder);
                                qualified_buf.push('/');
                                qualified_buf.push_str(s);
                                if let Some(score) = score_of(pattern, m, buf, &qualified_buf) {
                                    if top.wants(score) {
                                        top.push_owned(score, &qualified_buf, index(si as u64, i));
                                    }
                                }
                            }
                            None => {
                                if let Some(score) = score_of(pattern, m, buf, s) {
                                    if top.wants(score) {
                                        top.push(score, s, index(si as u64, i));
                                    }
                                }
                            }
                        }
                    }
                });
                top
            },
        )
        .reduce(|| TopK::new(MAX_ITEMS), TopK::merge);
    fn score_range<'a>(
        pattern: Option<&Pattern>,
        seg: u64,
        range: std::ops::Range<usize>,
        get: &dyn Fn(usize) -> Option<&'a LinkCompletion>,
    ) -> TopK<'a> {
        matcher::with_matcher(|m, buf| {
            let mut top = TopK::new(MAX_ITEMS);
            for i in range {
                let Some(c) = get(i) else { continue };
                let s = c.match_string();
                if let Some(score) = score_of(pattern, m, buf, s) {
                    if top.wants(score) {
                        top.push(score, s, (seg << 32) | i as u64);
                    }
                }
            }
            top
        })
    }
    const CHUNK: usize = 2048;
    let n_unres = snap.unresolved.len();
    let unres = (0..n_unres.div_ceil(CHUNK))
        .into_par_iter()
        .map(|c| {
            score_range(
                pattern,
                seg_unresolved,
                c * CHUNK..((c + 1) * CHUNK).min(n_unres),
                &unresolved,
            )
        })
        .reduce(|| TopK::new(MAX_ITEMS), TopK::merge);
    let days = score_range(pattern, seg_days, 0..snap.days.len(), &day);
    let top = files.merge(unres).merge(days).into_sorted();

    top.into_iter()
        .filter_map(|(score, idx)| {
            let (seg, i) = (idx >> 32, (idx & 0xffff_ffff) as usize);
            let c = if seg < n_files {
                let (f, fc) = &snap.files[seg as usize];
                let mut c = fc.completion(cx, *f, i)?;
                if let Some(folder) = folder(*f) {
                    qualify(&mut c, folder);
                }
                c
            } else if seg == seg_unresolved {
                unresolved(i)?.clone()
            } else {
                day(i)?.clone()
            };
            Some((c, score_sort_text(score)))
        })
        .collect()
}

/// Md link or wikilink completion (`MarkdownLinkCompleter` / `WikiLinkCompleter`).
pub(super) fn complete(cx: &Cx, lc: &LinkCompleter) -> Vec<CompletionItem> {
    let filter = match lc {
        LinkCompleter::Md(md) => {
            // Strip .md for matching: match strings use the file stem.
            let path = md.path.strip_suffix(".md").unwrap_or(&md.path);
            format!(
                "{}{}",
                path,
                md.infile
                    .as_ref()
                    .map(|i| format!("#{}", i.completion_string()))
                    .unwrap_or_default()
            )
        }
        LinkCompleter::Wiki(w) => w.cmp_text.clone(),
    };

    let ranked: Vec<(LinkCompletion, String)> = match lc {
        // Empty `[[`: recent files instead of matching.
        LinkCompleter::Wiki(w) if w.cmp_text.is_empty() => recent_completions(cx),
        // A folder-qualified query (`[[Limits/Pu`) matches and inserts notes by their path
        // from the vault root; only once a name follows the last `/` (#80/#408).
        LinkCompleter::Wiki(w) => {
            let qualified = w
                .cmp_text
                .rsplit_once('/')
                .is_some_and(|(_, name)| !name.is_empty());
            ranked_completions(cx, &filter, qualified)
        }
        LinkCompleter::Md(_) => ranked_completions(cx, &filter, false),
    };

    let mut ranked = ranked;
    ranked.truncate(MAX_ITEMS);
    ranked
        .into_par_iter()
        .map(|(c, sort_text)| CompletionItem {
            sort_text: Some(sort_text),
            ..c.item(cx, lc)
        })
        .collect()
}

/// Empty `[[`: targets of the open files, oldest modification first; sortText is the
/// file's mtime in seconds (as on `main`).
fn recent_completions(cx: &Cx) -> Vec<(LinkCompletion, String)> {
    let vault = cx.ctx.vault;
    let mut files: Vec<(FileId, SystemTime)> = cx
        .ctx
        .open_files
        .iter()
        .filter_map(|p| {
            let id = vault.file_id(p)?;
            Some((id, vault.entry(id)?.mtime))
        })
        .collect();
    files.sort_by_key(|(_, m)| *m);

    let heading_completions = cx.ctx.settings.heading_completions;
    let mut out = Vec::new();
    for (id, mtime) in files {
        let Ok(since) = mtime.duration_since(SystemTime::UNIX_EPOCH) else {
            continue;
        };
        let secs = since.as_secs().to_string();
        for target in query::targets_in_file(vault, id) {
            if !heading_completions && LinkCompletion::is_heading(&target) {
                continue;
            }
            for c in LinkCompletion::new(cx, &target) {
                out.push((c, secs.clone()));
                if out.len() >= MAX_ITEMS {
                    return out;
                }
            }
        }
    }
    out
}

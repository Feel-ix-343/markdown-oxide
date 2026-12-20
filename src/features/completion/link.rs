//! Markdown-link and wikilink completion, including alias and daily-note completions
//! (`main`'s link_completer.rs).

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::LazyLock;
use std::time::SystemTime;

use chrono::{Duration, NaiveDate};
use rayon::prelude::*;
use regex::Regex;
use tower_lsp::lsp_types::{
    CompletionItem, CompletionItemKind, CompletionItemLabelDetails, CompletionTextEdit,
    Documentation, InsertTextFormat, Position, Range, TextEdit,
};

use super::matcher::{fuzzy_match, score_sort_text};
use super::{char_col, Cx, MAX_ITEMS};
use crate::index::FileId;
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
                // Fix: `link_filenames_only` is documented for completion in general, but
                // `main` applied it only to markdown links. Wikilinks now drop the
                // `#heading` / `#^block` part too.
                let refname = match (settings.link_filenames_only, refname.find('#')) {
                    (true, Some(pos)) => &refname[..pos],
                    _ => refname,
                };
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

/// `main`'s `relative_date_string`.
fn relative_date_string(date: NaiveDate) -> Option<String> {
    let today = chrono::Local::now().date_naive();
    if today == date {
        return Some("today".to_string());
    }
    match (date - today).num_days() {
        1 => Some("tomorrow".to_string()),
        2..=7 => Some(format!("next {}", date.format("%A"))),
        -1 => Some("yesterday".to_string()),
        -7..=-1 => Some(format!("last {}", date.format("%A"))),
        _ => None,
    }
}

/// `date.format(fmt).to_string()` without panicking on an invalid format string.
fn format_date(date: NaiveDate, fmt: &str) -> Option<String> {
    let mut s = String::new();
    write!(s, "{}", date.format(fmt)).ok()?;
    Some(s)
}

impl DailyNote {
    fn relative_name(&self, cx: &Cx) -> Option<String> {
        let date = NaiveDate::parse_from_str(&self.ref_name, &cx.ctx.settings.dailynote).ok()?;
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
        let date = NaiveDate::parse_from_str(&filename, &cx.ctx.settings.dailynote).ok()?;
        let relative = relative_date_string(date)?;
        Some(DailyNote {
            match_string: format!("{relative}: {filename}"),
            ref_name: filename,
            target: Some(target.clone()),
        })
    }

    fn from_date(cx: &Cx, date: NaiveDate) -> Option<DailyNote> {
        let ref_name = format_date(date, &cx.ctx.settings.dailynote)?;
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
                let display = match self {
                    LinkCompletion::Alias { alias, .. } => Some(format!("${{1:{alias}}}")),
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

/// `main`'s `link_completions`: every target (minus a lone unresolved link under the cursor
/// and, unless enabled, headings) plus daily notes for the week around today.
fn link_completions(cx: &Cx) -> Vec<LinkCompletion> {
    let vault = cx.ctx.vault;
    let targets = query::all_targets(vault);

    let single_unresolved_under_cursor = query::reference_at(vault, cx.file, cx.position())
        .and_then(|(_, reference)| {
            query::resolve(vault, cx.file, reference)
                .into_iter()
                .find(|t| t.is_unresolved())
        })
        .filter(|t| query::references_to(vault, t).len() == 1);

    let heading_completions = cx.ctx.settings.heading_completions;

    let completions: Vec<LinkCompletion> = targets
        .par_iter()
        .filter(|t| Some(*t) != single_unresolved_under_cursor.as_ref())
        .filter(|t| heading_completions || !LinkCompletion::is_heading(t))
        .flat_map_iter(|t| LinkCompletion::new(cx, t))
        .collect();

    let refnames: HashSet<&str> = completions.iter().map(|c| c.refname()).collect();

    let today = chrono::Local::now().date_naive();
    let days: Vec<LinkCompletion> = (-7..=7)
        .filter_map(|i| today.checked_add_signed(Duration::try_days(i)?))
        .filter_map(|date| DailyNote::from_date(cx, date))
        .filter(|d| !refnames.contains(d.ref_name.as_str()))
        .map(LinkCompletion::DailyNote)
        .collect();

    let mut completions = completions;
    completions.extend(days);
    completions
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
        _ => fuzzy_match(
            &filter,
            link_completions(cx),
            |c| c.match_string(),
            &cx.ctx.settings.case_matching,
        )
        .into_iter()
        .take(MAX_ITEMS)
        .map(|(c, score)| (c, score_sort_text(score)))
        .collect(),
    };

    ranked
        .into_iter()
        .take(MAX_ITEMS)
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

use itertools::Itertools;
use rayon::prelude::*;
use tower_lsp::lsp_types::{
    Command, CompletionItem, CompletionItemKind, CompletionItemLabelDetails, Documentation,
    InsertTextFormat, MarkupContent, MarkupKind, Position, Range, TextEdit, Url,
};

use crate::{
    ui::preview_referenceable,
    vault::{get_obsidian_ref_path, Block, Referenceable},
};
use nanoid::nanoid;

use super::{
    link_completer::{LinkCompleter, MarkdownLinkCompleter, WikiLinkCompleter},
    matcher::{fuzzy_match_completions, Matchable},
    Completable, Completer,
};

pub struct UnindexedBlockCompleter<'a, T: LinkCompleter<'a>> {
    link_completer: T,
    new_id: String,
    __phantom: std::marker::PhantomData<&'a T>,
}

impl<'a, C: LinkCompleter<'a>> UnindexedBlockCompleter<'a, C> {
    fn from_link_completer(link_completer: C) -> Option<UnindexedBlockCompleter<'a, C>> {
        if link_completer.entered_refname().starts_with(' ') {
            Some(UnindexedBlockCompleter::new(link_completer))
        } else {
            None
        }
    }

    fn new(completer: C) -> Self {
        let rand_id = nanoid!(
            5,
            &['a', 'b', 'c', 'd', 'e', 'f', 'g', '1', '2', '3', '4', '5', '6', '7', '8', '9']
        );

        Self {
            link_completer: completer,
            new_id: rand_id,
            __phantom: std::marker::PhantomData,
        }
    }

    fn completables(&self) -> Vec<UnindexedBlock<'a>> {
        let blocks = self.link_completer.vault().select_blocks();
        let position = self.link_completer.position();
        let path = self.link_completer.path();

        blocks
            .into_par_iter()
            .filter(|block| {
                // Skip only the line being typed on, not other notes' blocks
                // that happen to sit at the same position.
                !(block.file == path
                    && block.range.start.line <= position.line
                    && block.range.start.character <= position.character
                    && block.range.end.line >= position.line
                    && block.range.end.character >= position.character)
            })
            .map(UnindexedBlock)
            .collect::<Vec<_>>()
    }

    fn grep_match_text(&self) -> String {
        self.link_completer.entered_refname()
    }
}

impl<'a> Completer<'a> for UnindexedBlockCompleter<'a, MarkdownLinkCompleter<'a>> {
    fn construct(context: super::Context<'a>, line: usize, character: usize) -> Option<Self>
    where
        Self: Sized,
    {
        let markdown_link_completer = MarkdownLinkCompleter::construct(context, line, character)?;

        Self::from_link_completer(markdown_link_completer)
    }

    fn completions(
        &self,
    ) -> Vec<impl super::Completable<'a, UnindexedBlockCompleter<'a, MarkdownLinkCompleter<'a>>>>
    where
        Self: Sized,
    {
        let completables = self.completables();

        let grep_match_text = self.grep_match_text();

        let matches = fuzzy_match_completions(
            &grep_match_text,
            completables,
            &self.link_completer.settings().case_matching,
        );

        matches
    }

    type FilterParams = <MarkdownLinkCompleter<'a> as Completer<'a>>::FilterParams;
    fn completion_filter_text(&self, params: Self::FilterParams) -> String {
        self.link_completer.completion_filter_text(params)
    }
}

impl<'a> Completer<'a> for UnindexedBlockCompleter<'a, WikiLinkCompleter<'a>> {
    fn construct(context: super::Context<'a>, line: usize, character: usize) -> Option<Self>
    where
        Self: Sized,
    {
        let wiki_link_completer = WikiLinkCompleter::construct(context, line, character)?;

        UnindexedBlockCompleter::from_link_completer(wiki_link_completer)
    }

    fn completions(&self) -> Vec<impl Completable<'a, Self>>
    where
        Self: Sized,
    {
        let completables = self.completables();
        let filter_text = self.grep_match_text();
        let matches = fuzzy_match_completions(
            &filter_text,
            completables,
            &self.link_completer.settings().case_matching,
        );

        matches
    }

    type FilterParams = <WikiLinkCompleter<'a> as Completer<'a>>::FilterParams;
    fn completion_filter_text(&self, params: Self::FilterParams) -> String {
        self.link_completer.completion_filter_text(params)
    }
}

/// The block's line in bold between its neighbours.
fn preview_unindexed<'a, T: LinkCompleter<'a>>(
    completer: &UnindexedBlockCompleter<'a, T>,
    block: &Block<'a>,
) -> Option<Documentation> {
    Some(Documentation::MarkupContent(MarkupContent {
        kind: MarkupKind::Markdown,
        value: (block.range.start.line as isize - 1..=block.range.start.line as isize + 1)
            .flat_map(|i| {
                Some((
                    completer
                        .link_completer
                        .vault()
                        .select_line(block.file, i)?,
                    i,
                ))
            })
            .map(|(iter, ln)| {
                if ln == block.range.start.line as isize {
                    // highlight the block to be referenced
                    format!("**{}**\n", String::from_iter(iter).trim())
                } else {
                    String::from_iter(iter)
                }
            })
            .join(""),
    }))
}

struct UnindexedBlock<'a>(Block<'a>);

impl<'a> UnindexedBlock<'a> {
    /// Return the refname and completion item
    ///
    /// Wikilinks name the target by file name, like every other wikilink
    /// completion, unless another note shares that name (#421); markdown links
    /// use its path from the vault root.
    /// A markdown link with `link_filenames_only` carries no block id, so an
    /// unindexed block is then linked without writing an id into it (#485).
    fn partial_completion<T: LinkCompleter<'a>>(
        &self,
        completer: &'a UnindexedBlockCompleter<'a, T>,
        wiki: bool,
    ) -> Option<(String, CompletionItem)> {
        let rand_id = &completer.new_id;

        let vault = completer.link_completer.vault();
        let stem = self.0.file.file_stem()?;
        let stem_is_unique = || {
            vault
                .md_files
                .keys()
                .filter(|path| path.file_stem() == Some(stem))
                .nth(1)
                .is_none()
        };
        let path_ref = if wiki && stem_is_unique() {
            stem.to_str()?.to_string()
        } else {
            get_obsidian_ref_path(completer.link_completer.vault().root_dir(), self.0.file)?
        };
        let needs_id = wiki || !completer.link_completer.settings().link_filenames_only;
        let url = Url::from_file_path(self.0.file).ok()?;

        let block = &self.0;

        // check if the block is already indexed
        let (documentation, command, kind, label_detail, refname): (
            Option<Documentation>,
            Option<Command>,
            CompletionItemKind,
            Option<CompletionItemLabelDetails>,
            String,
        ) = match completer
            .link_completer
            .vault()
            .select_referenceable_nodes(Some(block.file))
            .into_par_iter()
            .find_any(|referenceable| match referenceable {
                Referenceable::IndexedBlock(_path, indexed_block) => {
                    indexed_block.range.start.line == block.range.start.line
                }
                _ => false,
            }) {
            Some(ref referenceable @ Referenceable::IndexedBlock(_, indexed_block)) => (
                preview_referenceable(completer.link_completer.vault(), referenceable)
                    .map(Documentation::MarkupContent),
                None,
                CompletionItemKind::REFERENCE,
                Some(CompletionItemLabelDetails {
                    detail: Some("Indexed Block".to_string()),
                    description: None,
                }),
                format!("{}#^{}", path_ref, indexed_block.index),
            ),
            _ if !needs_id => (
                preview_unindexed(completer, block),
                None,
                CompletionItemKind::TEXT,
                None,
                path_ref.clone(),
            ),
            _ => (
                preview_unindexed(completer, block),
                Some(Command {
                    title: "Insert Block Reference Into File".into(),
                    command: "apply_edits".into(),
                    arguments: Some(vec![serde_json::to_value(
                        tower_lsp::lsp_types::WorkspaceEdit {
                            changes: Some(
                                vec![(
                                    url,
                                    vec![TextEdit {
                                        range: Range {
                                            start: Position {
                                                line: block.range.end.line,
                                                character: block.range.end.character,
                                            },
                                            end: Position {
                                                line: block.range.end.line,
                                                character: block.range.end.character,
                                            },
                                        },
                                        new_text: format!("   ^{}", rand_id),
                                    }],
                                )]
                                .into_iter()
                                .collect(),
                            ),
                            change_annotations: None,
                            document_changes: None,
                        },
                    )
                    .ok()?]),
                }),
                CompletionItemKind::TEXT,
                None,
                format!("{}#^{}", path_ref, rand_id),
            ),
        };

        Some((
            refname,
            CompletionItem {
                label: block.text.to_string(),
                documentation,
                // Insert the index for the block
                command,
                kind: Some(kind),
                label_details: label_detail,
                ..Default::default()
            },
        ))
    }
}

impl<'a> Completable<'a, UnindexedBlockCompleter<'a, MarkdownLinkCompleter<'a>>>
    for UnindexedBlock<'a>
{
    fn completions(
        &self,
        completer: &UnindexedBlockCompleter<'a, MarkdownLinkCompleter<'a>>,
    ) -> Option<CompletionItem> {
        let (refname, partial_completion) = self.partial_completion(completer, false)?;

        let binding = completer.link_completer.entered_refname();
        let display = &binding.trim();

        Some(CompletionItem {
            text_edit: Some(
                completer
                    .link_completer
                    .completion_text_edit(Some(&format!("${{1:{}}}", display)), &refname),
            ),
            filter_text: Some(
                completer.completion_filter_text(&completer.link_completer.entered_refname()),
            ),
            insert_text_format: Some(InsertTextFormat::SNIPPET),
            ..partial_completion
        })
    }
}

impl<'a> Completable<'a, UnindexedBlockCompleter<'a, WikiLinkCompleter<'a>>>
    for UnindexedBlock<'a>
{
    fn completions(
        &self,
        completer: &UnindexedBlockCompleter<'a, WikiLinkCompleter<'a>>,
    ) -> Option<CompletionItem> {
        let (refname, partial_completion) = self.partial_completion(completer, true)?;

        let binding = completer.link_completer.entered_refname();
        let display = &binding.trim();

        Some(CompletionItem {
            text_edit: Some(
                completer
                    .link_completer
                    .completion_text_edit(Some(&format!("${{1:{}}}", display)), &refname),
            ),
            filter_text: Some(
                completer.completion_filter_text(&completer.link_completer.entered_refname()),
            ),
            insert_text_format: Some(InsertTextFormat::SNIPPET),
            ..partial_completion
        })
    }
}

impl Matchable for UnindexedBlock<'_> {
    fn match_string(&self) -> &str {
        &self.0.text
    }
}

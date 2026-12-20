//! One-pass, CommonMark-aware scanner. Owner: parser worker. See REWRITE.md.

use crate::model::{ParseOptions, ParsedDoc};

/// Parse a whole document. `file_stem` is used as the file part of links without one
/// (`[[#Heading]]`). Never panics, for any input.
pub fn parse(text: &str, file_stem: &str, opts: &ParseOptions) -> ParsedDoc {
    let _ = (file_stem, opts);
    ParsedDoc {
        text: text.into(),
        lines: crate::text::LineIndex::new(text),
        ..Default::default()
    }
}

/// `main`'s heading slug: spaces -> `-`.
pub fn heading_to_slug(heading: &str) -> String {
    heading.replace(' ', "-")
}

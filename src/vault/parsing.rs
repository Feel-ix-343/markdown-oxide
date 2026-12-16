use once_cell::sync::Lazy;
use regex::Regex;
use ropey::Rope;

use super::{MyRange, Rangeable};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MDCodeBlock {
    range: MyRange,
}

impl MDCodeBlock {
    #[cfg(test)]
    pub fn new(text: &str) -> std::vec::IntoIter<MDCodeBlock> {
        let rope = Rope::from_str(text);
        Self::parse(text, &rope).collect::<Vec<_>>().into_iter()
    }

    /// `rope` must be built from `text`; it is shared with the other sub-parsers
    /// so byte ranges convert to positions without rebuilding it per block.
    pub fn parse<'a>(text: &'a str, rope: &'a Rope) -> impl Iterator<Item = MDCodeBlock> + 'a {

        let fenced = fenced_block_byte_ranges(text)
            .into_iter()
            .map(|range| MDCodeBlock {
                range: MyRange::from_range(rope, range),
            })
            .collect::<Vec<_>>();

        static SHORT_RE: Lazy<Regex> = Lazy::new(|| {
            Regex::new(r"(?<fullblock>`[^`\n]+?`)")
                .expect("Short code-block Regex Not Constructing")
        });

        let short = SHORT_RE
            .captures_iter(text)
            .flat_map(|captures| Some(captures.name("fullblock")?.range()))
            .map(|range| MDCodeBlock {
                range: MyRange::from_range(rope, range),
            })
            .collect::<Vec<_>>();

        fenced.into_iter().chain(short)
    }
}

/// An open fenced code block while scanning.
struct OpenFence {
    /// `b'`'` or `b'~'`.
    ch: u8,
    /// Length of the opening fence run; the closer must be at least this long.
    len: usize,
    /// Number of `>` blockquote markers in front of the opening fence.
    quote_depth: usize,
    /// Column (after blockquote markers) where the opening fence starts. A fence that is
    /// indented or follows a list marker lives inside a list item.
    column: usize,
    /// Byte offset of the opening fence characters.
    start: usize,
}

/// Byte ranges of fenced code blocks (```` ``` ```` and `~~~`), in one pass over the lines.
///
/// Follows CommonMark closely enough for reference exclusion:
/// - fences may be indented and may sit inside list items (`- ```py`) and blockquotes (`> ```py`);
/// - the closer uses the same character, is at least as long as the opener and has nothing
///   after it but whitespace; its indentation does not have to match the opener's;
/// - a backtick opener's info string can't contain a backtick, so "```foo```" is inline code;
/// - an unclosed fence runs to the end of its container: the end of the file at top level,
///   the first line that drops a blockquote marker inside a blockquote, or the first
///   non-blank line indented less than the fence inside a list item.
///
/// Each range starts at the opening fence characters and ends after the closing fence
/// characters (or at the end of the last line of the block when unclosed).
fn fenced_block_byte_ranges(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut blocks = Vec::new();
    let mut open: Option<OpenFence> = None;
    // End of the previous line's content (excluding the line break).
    let mut prev_line_end = 0;

    let mut line_start = 0;
    while line_start <= text.len() {
        let line_end_with_break = text[line_start..]
            .find('\n')
            .map(|i| line_start + i + 1)
            .unwrap_or(text.len());
        let line = text[line_start..line_end_with_break]
            .trim_end_matches('\n')
            .trim_end_matches('\r');
        let line_end = line_start + line.len();

        let (quote_depth, after_quotes) = strip_blockquote_markers(line);
        let content = after_quotes.trim_start_matches([' ', '\t']);
        let indent = after_quotes.len() - content.len();

        // Whether this line was the closing fence of the open block.
        let mut closed_here = false;
        if let Some(fence) = &open {
            let left_quote = fence.quote_depth > 0 && quote_depth < fence.quote_depth;
            if !left_quote && is_fence_close(content, fence.ch, fence.len) {
                let close_len = content.bytes().take_while(|b| *b == fence.ch).count();
                let close_end = line_end - content.len() + close_len;
                blocks.push(fence.start..close_end);
                open = None;
                closed_here = true;
            } else if left_quote
                || (fence.column > 0 && !content.is_empty() && indent < fence.column)
            {
                // The container (blockquote / list item) ended, which ends the fence too.
                // This line is outside the fence, so it may open a new one below.
                blocks.push(fence.start..prev_line_end.max(fence.start));
                open = None;
            }
        }

        if open.is_none() && !closed_here {
            let (marker_len, after_marker) = strip_list_markers(content);
            if let Some((ch, len)) = fence_open(after_marker) {
                let fence_offset = line.len() - after_marker.len();
                open = Some(OpenFence {
                    ch,
                    len,
                    quote_depth,
                    column: indent + marker_len,
                    start: line_start + fence_offset,
                });
            }
        }

        prev_line_end = line_end;
        if line_end_with_break == text.len() {
            break;
        }
        line_start = line_end_with_break;
    }

    if let Some(fence) = open {
        blocks.push(fence.start..prev_line_end.max(fence.start));
    }

    blocks
}

/// Strips leading `>` blockquote markers (each with optional surrounding spaces).
fn strip_blockquote_markers(line: &str) -> (usize, &str) {
    let mut depth = 0;
    let mut rest = line;
    loop {
        let trimmed = rest.trim_start_matches([' ', '\t']);
        match trimmed.strip_prefix('>') {
            Some(after) => {
                depth += 1;
                rest = after.strip_prefix(' ').unwrap_or(after);
            }
            None => return (depth, rest),
        }
    }
}

/// Strips leading list markers (`-`, `*`, `+`, `1.`, `1)`), each followed by whitespace,
/// so a fence opened on the list item's own line (`- ```py`) is recognized. Returns the
/// number of bytes stripped and the rest.
fn strip_list_markers(content: &str) -> (usize, &str) {
    let mut rest = content;
    loop {
        let bytes = rest.as_bytes();
        let marker_len = match bytes.first() {
            Some(b'-' | b'*' | b'+') => 1,
            Some(b'0'..=b'9') => {
                let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
                match bytes.get(digits) {
                    Some(b'.' | b')') if digits <= 9 => digits + 1,
                    _ => break,
                }
            }
            _ => break,
        };
        let after = &rest[marker_len..];
        let trimmed = after.trim_start_matches([' ', '\t']);
        if trimmed.len() == after.len() {
            // A marker must be followed by whitespace (`-foo` is not a list item).
            break;
        }
        rest = trimmed;
    }
    (content.len() - rest.len(), rest)
}

/// `Some((fence char, fence length))` if `content` (already de-indented) opens a fence.
fn fence_open(content: &str) -> Option<(u8, usize)> {
    let ch = *content.as_bytes().first()?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let len = content.bytes().take_while(|b| *b == ch).count();
    if len < 3 {
        return None;
    }
    // CommonMark: a backtick fence's info string cannot contain backticks.
    if ch == b'`' && content[len..].contains('`') {
        return None;
    }
    Some((ch, len))
}

fn is_fence_close(content: &str, ch: u8, open_len: usize) -> bool {
    let len = content.bytes().take_while(|b| *b == ch).count();
    len >= open_len && content[len..].trim().is_empty()
}

impl Rangeable for MDCodeBlock {
    fn range(&self) -> &MyRange {
        &self.range
    }
}

#[cfg(test)]
mod tests {
    use itertools::Itertools;
    use tower_lsp::lsp_types::{Position, Range};

    use super::MDCodeBlock;

    #[test]
    fn test_code_block_parsing() {
        let test = r"```python
# Comment

x = 5
```";

        let parsed = MDCodeBlock::new(test).collect_vec();

        let expected = vec![MDCodeBlock {
            range: Range {
                start: Position {
                    line: 0,
                    character: 0,
                },
                end: Position {
                    line: 4,
                    character: 3,
                },
            }
            .into(),
        }];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn test_code_block_parsing_later_in_file() {
        let test = r"



```python
# Comment

x = 5
```


fj aklfjd 

";

        let parsed = MDCodeBlock::new(test).collect_vec();

        let expected = vec![MDCodeBlock {
            range: Range {
                start: Position {
                    line: 4,
                    character: 0,
                },
                end: Position {
                    line: 8,
                    character: 3,
                },
            }
            .into(),
        }];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn test_multiple_codeblocks() {
        let test = r"



```python
# Comment

x = 5
```



```python
# Comment

x = 5
```


fj aklfjd 

";

        let parsed = MDCodeBlock::new(test).collect_vec();

        let expected = vec![
            MDCodeBlock {
                range: Range {
                    start: Position {
                        line: 4,
                        character: 0,
                    },
                    end: Position {
                        line: 8,
                        character: 3,
                    },
                }
                .into(),
            },
            MDCodeBlock {
                range: Range {
                    start: Position {
                        line: 12,
                        character: 0,
                    },
                    end: Position {
                        line: 16,
                        character: 3,
                    },
                }
                .into(),
            },
        ];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn test_multiple_codeblocks_odd() {
        let test = r"



```
# Comment

x = 5
```



``` python another
# Comment

x = 5
```


fj aklfjd 

";

        let parsed = MDCodeBlock::new(test).collect_vec();

        let expected = vec![
            MDCodeBlock {
                range: Range {
                    start: Position {
                        line: 4,
                        character: 0,
                    },
                    end: Position {
                        line: 8,
                        character: 3,
                    },
                }
                .into(),
            },
            MDCodeBlock {
                range: Range {
                    start: Position {
                        line: 12,
                        character: 0,
                    },
                    end: Position {
                        line: 16,
                        character: 3,
                    },
                }
                .into(),
            },
        ];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn test_indented_fenced_codeblock_in_list_item() {
        // Fences inside list items are indented; they must still be code blocks.
        let test = "1. List item\n\n   ```toml\n   [[not_a_wikilink]]\n   ```\n";

        let parsed = MDCodeBlock::new(test).collect_vec();

        let expected = vec![MDCodeBlock {
            range: Range {
                start: Position {
                    line: 2,
                    character: 3,
                },
                end: Position {
                    line: 4,
                    character: 6,
                },
            }
            .into(),
        }];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn test_short_code_block_parsing() {
        let test = r" fjdlf jdlk  `test code block` jfkl dlk j";

        let parsed = MDCodeBlock::new(test).collect_vec();

        let expected = vec![MDCodeBlock {
            range: Range {
                start: Position {
                    line: 0,
                    character: 13,
                },
                end: Position {
                    line: 0,
                    character: 30,
                },
            }
            .into(),
        }];

        assert_eq!(parsed, expected)
    }

    #[test]
    fn test_short_code_block_parsing_multiple() {
        let test = r" fjdlf jdlk  `test code block` jfkl `dlk` j";

        let parsed = MDCodeBlock::new(test).collect_vec();

        let expected = vec![
            MDCodeBlock {
                range: Range {
                    start: Position {
                        line: 0,
                        character: 13,
                    },
                    end: Position {
                        line: 0,
                        character: 30,
                    },
                }
                .into(),
            },
            MDCodeBlock {
                range: Range {
                    start: Position {
                        line: 0,
                        character: 36,
                    },
                    end: Position {
                        line: 0,
                        character: 41,
                    },
                }
                .into(),
            },
        ];

        assert_eq!(parsed, expected)
    }
}

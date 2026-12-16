use once_cell::sync::Lazy;
use regex::Regex;
use ropey::Rope;

use super::{MyRange, Rangeable};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MDCodeBlock {
    range: MyRange,
}

impl MDCodeBlock {
    pub fn new(text: &str) -> impl Iterator<Item = MDCodeBlock> + '_ {
        static RE: Lazy<Regex> = Lazy::new(|| {
            // Allow CommonMark / list-item indentation before opening and closing
            // fences. `(^|\n)```...``` ` missed indented fences inside lists, so
            // wiki-links in those blocks were treated as references (#471).
            Regex::new(r"(^|\n)[ \t]*(?<fullblock>```[^\n]*\n(?<code>(\n|.)*?)\n[ \t]*```)")
                .expect("Codeblock Regex Not Constructing")
        });

        let captures = RE.captures_iter(text);

        static SHORT_RE: Lazy<Regex> = Lazy::new(|| {
            Regex::new(r"(?<fullblock>`[^`\n]+?`)")
                .expect("Short code-block Regex Not Constructing")
        });

        let short_captures = SHORT_RE.captures_iter(text);

        // Build the rope once per file rather than once per block, which made this
        // O(file size * blocks) on large files.
        let rope = Rope::from_str(text);

        captures
            .chain(short_captures)
            .flat_map(|captures| Some(captures.name("fullblock")?.range()))
            .map(|range| MDCodeBlock {
                range: MyRange::from_range(&rope, range),
            })
            .collect::<Vec<_>>()
            .into_iter()
    }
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

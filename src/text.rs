//! Line index over a document's text: byte offsets <-> LSP positions.
//!
//! Columns are Unicode scalar values (chars), matching `main` (which used ropey char offsets).
//! Built once per parse; every conversion is a binary search plus a scan of one line.

use tower_lsp::lsp_types::{Position, Range};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LineIndex {
    /// Byte offset of the start of every line. Always starts with 0. A trailing newline
    /// produces a final empty line (same as ropey's `len_lines`).
    line_starts: Vec<usize>,
    len: usize,
}

impl LineIndex {
    pub fn new(text: &str) -> LineIndex {
        let mut line_starts = Vec::with_capacity(text.len() / 32 + 1);
        line_starts.push(0);
        let b = text.as_bytes();
        let mut i = 0;
        while let Some(p) = memchr(b'\n', &b[i..]) {
            i += p + 1;
            line_starts.push(i);
        }
        LineIndex {
            line_starts,
            len: text.len(),
        }
    }

    /// Number of lines (ropey semantics: "a\n" has 2 lines, "" has 1).
    pub fn len_lines(&self) -> usize {
        self.line_starts.len()
    }

    /// Byte range of line `line` including its trailing `\n` (if any).
    pub fn line_span(&self, line: usize) -> Option<std::ops::Range<usize>> {
        let start = *self.line_starts.get(line)?;
        let end = self.line_starts.get(line + 1).copied().unwrap_or(self.len);
        Some(start..end)
    }

    /// Line `line` including its trailing newline (`main`'s `select_line` semantics).
    pub fn line_with_eol<'t>(&self, text: &'t str, line: usize) -> Option<&'t str> {
        text.get(self.line_span(line)?)
    }

    /// Line `line` without the trailing `\n` / `\r\n`.
    pub fn line<'t>(&self, text: &'t str, line: usize) -> Option<&'t str> {
        let l = self.line_with_eol(text, line)?;
        let l = l.strip_suffix('\n').unwrap_or(l);
        Some(l.strip_suffix('\r').unwrap_or(l))
    }

    /// Line number containing byte `offset`.
    pub fn line_of(&self, offset: usize) -> usize {
        match self.line_starts.binary_search(&offset) {
            Ok(i) => i,
            Err(i) => i - 1,
        }
    }

    /// Byte offset -> Position (char column). `offset` is clamped to the text length and
    /// must lie on a char boundary of `text`.
    pub fn position(&self, text: &str, offset: usize) -> Position {
        let offset = offset.min(self.len);
        let line = self.line_of(offset);
        let start = self.line_starts[line];
        let character = text[start..offset].chars().count();
        Position {
            line: line as u32,
            character: character as u32,
        }
    }

    pub fn range(&self, text: &str, span: std::ops::Range<usize>) -> Range {
        Range {
            start: self.position(text, span.start),
            end: self.position(text, span.end),
        }
    }

    /// Position (char column) -> byte offset. Columns past the end of the line clamp to the
    /// line end (before its newline); lines past the end return None.
    pub fn offset(&self, text: &str, pos: Position) -> Option<usize> {
        let span = self.line_span(pos.line as usize)?;
        let line = &text[span.clone()];
        let mut off = span.start;
        for (n, c) in line.chars().enumerate() {
            if n == pos.character as usize || c == '\n' {
                return Some(off);
            }
            off += c.len_utf8();
        }
        Some(off)
    }
}

/// Offset of the first `needle` byte in `hay` (eight bytes per step).
pub(crate) fn memchr(needle: u8, hay: &[u8]) -> Option<usize> {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    let pat = LO * u64::from(needle);
    let mut chunks = hay.chunks_exact(8);
    let mut base = 0;
    for c in &mut chunks {
        let x = u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]) ^ pat;
        // Some byte of `x` is zero (exact test; it can only flag false positives above a
        // true zero byte, and the scan below finds the first true match).
        if x.wrapping_sub(LO) & !x & HI != 0 {
            return c.iter().position(|&b| b == needle).map(|p| base + p);
        }
        base += 8;
    }
    chunks
        .remainder()
        .iter()
        .position(|&b| b == needle)
        .map(|p| base + p)
}

/// True if `pos` lies within `range` (inclusive at both ends, as `main` did).
pub fn range_contains(range: &Range, pos: Position) -> bool {
    (range.start.line, range.start.character) <= (pos.line, pos.character)
        && (pos.line, pos.character) <= (range.end.line, range.end.character)
}

/// True if `inner` lies fully within `outer` (inclusive).
pub fn range_includes(outer: &Range, inner: &Range) -> bool {
    range_contains(outer, inner.start) && range_contains(outer, inner.end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_are_char_based() {
        let text = "’’’󰌶 is a [[link]]\nnext";
        let idx = LineIndex::new(text);
        let off = text.find("[[").unwrap();
        assert_eq!(idx.position(text, off), Position::new(0, 10));
        assert_eq!(idx.offset(text, Position::new(0, 10)), Some(off));
        assert_eq!(idx.position(text, text.len()), Position::new(1, 4));
        assert_eq!(idx.len_lines(), 2);
        assert_eq!(idx.line(text, 1), Some("next"));
        assert_eq!(idx.line_with_eol(text, 0).unwrap().ends_with('\n'), true);
    }

    #[test]
    fn trailing_newline_makes_empty_last_line() {
        let idx = LineIndex::new("a\n");
        assert_eq!(idx.len_lines(), 2);
        assert_eq!(LineIndex::new("").len_lines(), 1);
    }

    #[test]
    fn memchr_matches_position() {
        let mut x: u64 = 12345;
        for len in 0..80usize {
            for _ in 0..200 {
                let hay: Vec<u8> = (0..len)
                    .map(|_| {
                        x = x
                            .wrapping_mul(6364136223846793005)
                            .wrapping_add(1442695040888963407);
                        [b'a', b'\n', 0x80, 0xff, 0x0a ^ 0x80, 0][(x >> 33) as usize % 6]
                    })
                    .collect();
                for needle in [b'\n', b'a', 0, 0xff, 0x80, b'['] {
                    assert_eq!(memchr(needle, &hay), hay.iter().position(|&b| b == needle));
                }
            }
        }
    }
}

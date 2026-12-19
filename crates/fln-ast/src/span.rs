//! Source byte spans, line/column lookup tables, and span-annotated values for FLN diagnostics.

use alloc::vec;
use alloc::vec::Vec;
use core::fmt;
use core::ops::Range;

/// A 1-based line and Unicode scalar column position within a source document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LineCol {
    /// 1-based line number.
    pub line: usize,
    /// 1-based column number measured in Unicode scalar values.
    pub column: usize,
}

impl LineCol {
    /// Creates a new 1-based [`LineCol`] position.
    pub const fn new(line: usize, column: usize) -> Self {
        Self { line, column }
    }
}

impl fmt::Display for LineCol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.line, self.column)
    }
}

/// Precomputed byte-offset index for fast $O(\log L)$ line and column lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineIndex {
    line_starts: Vec<usize>,
}

impl LineIndex {
    /// Builds a [`LineIndex`] for `source` in a single $O(N)$ pass.
    pub fn new(source: &str) -> Self {
        let mut line_starts = vec![0];
        for (idx, &b) in source.as_bytes().iter().enumerate() {
            if b == b'\n' {
                line_starts.push(idx + 1);
            }
        }
        Self { line_starts }
    }

    /// Returns the total number of lines in the indexed document (at least `1`).
    pub fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    /// Resolves a UTF-8 byte `offset` into a 1-based [`LineCol`] in $O(\log L)$ time.
    ///
    /// Offsets past the end of `source` are clamped to `source.len()`, mid-character
    /// offsets are snapped backward to the nearest UTF-8 boundary, and an offset
    /// pointing at `\n` in a `\r\n` terminator is aligned to the end of the visible
    /// line (before `\r`).
    pub fn line_col(&self, source: &str, offset: usize) -> LineCol {
        let mut clamped = clamp_char_boundary(source, offset);
        let line_idx = match self.line_starts.binary_search(&clamped) {
            Ok(idx) => idx,
            Err(next) => next.saturating_sub(1),
        };
        let line_start = clamp_char_boundary(source, self.line_starts[line_idx]).min(clamped);
        let bytes = source.as_bytes();
        if clamped > line_start && bytes.get(clamped) == Some(&b'\n') && bytes[clamped - 1] == b'\r'
        {
            clamped -= 1;
        }
        let prefix = &source[line_start..clamped];
        let col = if prefix.is_ascii() {
            prefix.len() + 1
        } else {
            prefix.chars().count() + 1
        };
        LineCol {
            line: line_idx + 1,
            column: col,
        }
    }

    /// Returns the byte range of 1-based `line` excluding any trailing `\r\n` or `\n`.
    ///
    /// Returns `None` if `line` is out of bounds or does not correspond to a valid
    /// UTF-8 slice of `source`.
    pub fn line_range(&self, source: &str, line: usize) -> Option<Range<usize>> {
        if line == 0 || line > self.line_starts.len() {
            return None;
        }
        let start = self.line_starts[line - 1];
        let raw_end = if line < self.line_starts.len() {
            self.line_starts[line]
        } else {
            source.len()
        };
        if start > source.len()
            || raw_end > source.len()
            || start > raw_end
            || !source.is_char_boundary(start)
            || !source.is_char_boundary(raw_end)
        {
            return None;
        }
        let mut end = raw_end;
        let bytes = source.as_bytes();
        if end > start && bytes[end - 1] == b'\n' {
            end -= 1;
            if end > start && bytes[end - 1] == b'\r' {
                end -= 1;
            }
        }
        Some(start..end)
    }

    /// Returns the text of 1-based `line` without its trailing line terminator.
    pub fn line_text<'a>(&self, source: &'a str, line: usize) -> Option<&'a str> {
        let range = self.line_range(source, line)?;
        source.get(range)
    }
}

pub(crate) fn clamp_char_boundary(source: &str, offset: usize) -> usize {
    let mut pos = offset.min(source.len());
    while pos > 0 && !source.is_char_boundary(pos) {
        pos -= 1;
    }
    pos
}

/// A half-open UTF-8 byte range `[start, end)` within an FLN source document.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Span {
    /// Inclusive start byte offset.
    pub start: usize,
    /// Exclusive end byte offset.
    pub end: usize,
}

impl Span {
    /// Creates a new byte span `[start, end)`.
    pub const fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    /// Returns this span as a [`Range<usize>`].
    pub const fn range(self) -> Range<usize> {
        self.start..self.end
    }

    /// Returns the byte length of this span.
    pub const fn len(self) -> usize {
        self.end.saturating_sub(self.start)
    }

    /// Returns `true` if `start >= end`.
    pub const fn is_empty(self) -> bool {
        self.end <= self.start
    }

    /// Returns `true` if `offset` lies within `[self.start, self.end)`.
    pub const fn contains(self, offset: usize) -> bool {
        self.start <= offset && offset < self.end
    }

    /// Returns `true` if `self` and `other` overlap by at least one byte (or share an empty point).
    pub const fn intersects(self, other: Self) -> bool {
        if self.is_empty() || other.is_empty() {
            self.start == self.end && other.start == other.end && self.start == other.start
        } else {
            self.start < other.end && other.start < self.end
        }
    }

    /// Safely slices `source` by this span, returning `None` if out of bounds or not on UTF-8 boundaries.
    pub fn slice(self, source: &str) -> Option<&str> {
        if self.start > self.end {
            return None;
        }
        source.get(self.start..self.end)
    }

    /// Returns the smallest span covering both `self` and `other`.
    #[must_use]
    pub const fn merge(self, other: Self) -> Self {
        let start = if self.start < other.start {
            self.start
        } else {
            other.start
        };
        let end = if self.end > other.end {
            self.end
        } else {
            other.end
        };
        Self { start, end }
    }
}

impl fmt::Display for Span {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}..{}", self.start, self.end)
    }
}

impl From<Range<usize>> for Span {
    fn from(range: Range<usize>) -> Self {
        Self {
            start: range.start,
            end: range.end,
        }
    }
}

impl From<Span> for Range<usize> {
    fn from(span: Span) -> Self {
        span.start..span.end
    }
}

/// A value paired with its source [`Span`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Spanned<T> {
    value: T,
    span: Span,
}

impl<T> Spanned<T> {
    /// Pairs `value` with its source `span`.
    pub const fn new(value: T, span: Span) -> Self {
        Self { value, span }
    }

    /// Returns the source span of this value.
    pub const fn span(&self) -> Span {
        self.span
    }

    /// Borrows the inner value.
    pub const fn get_ref(&self) -> &T {
        &self.value
    }

    /// Mutably borrows the inner value.
    pub const fn get_mut(&mut self) -> &mut T {
        &mut self.value
    }

    /// Unwraps the inner value, discarding its span.
    pub fn into_inner(self) -> T {
        self.value
    }

    /// Borrows the inner value while preserving the span.
    pub const fn as_ref(&self) -> Spanned<&T> {
        Spanned {
            value: &self.value,
            span: self.span,
        }
    }

    /// Mutably borrows the inner value while preserving the span.
    pub const fn as_mut(&mut self) -> Spanned<&mut T> {
        Spanned {
            value: &mut self.value,
            span: self.span,
        }
    }

    /// Transforms the inner value while keeping the same [`Span`].
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Spanned<U> {
        Spanned {
            value: f(self.value),
            span: self.span,
        }
    }

    /// Fallibly transforms the inner value while keeping the same [`Span`].
    pub fn try_map<U, E>(self, f: impl FnOnce(T) -> Result<U, E>) -> Result<Spanned<U>, E> {
        Ok(Spanned {
            value: f(self.value)?,
            span: self.span,
        })
    }
}

#[cfg(test)]
mod tests {
    use alloc::format;
    use alloc::string::ToString as _;

    use super::*;

    #[test]
    fn line_index_resolves_ascii_utf8_and_crlf() {
        let src = "first\r\nλ = 42\nend";
        let index = LineIndex::new(src);
        assert_eq!(index.line_count(), 3);
        assert_eq!(index.line_text(src, 1), Some("first"));
        assert_eq!(index.line_text(src, 2), Some("λ = 42"));
        assert_eq!(index.line_text(src, 3), Some("end"));
        assert_eq!(index.line_text(src, 0), None);
        assert_eq!(index.line_text(src, 4), None);

        let four_offset = src.find("42").expect("42");
        assert_eq!(index.line_col(src, four_offset), LineCol::new(2, 5));
        assert_eq!(index.line_col(src, src.len() + 10), LineCol::new(3, 4));

        let sp = Span::new(four_offset, four_offset + 2);
        assert_eq!(sp.slice(src), Some("42"));
        assert!(sp.contains(four_offset));
        assert!(!sp.contains(four_offset + 2));
        assert_eq!(
            sp.to_string(),
            format!("{four_offset}..{}", four_offset + 2)
        );

        // CRLF `\n` byte aligns to end of line content (same column as `\r`).
        let cr_off = src.find('\r').expect("cr");
        assert_eq!(index.line_col(src, cr_off), LineCol::new(1, 6));
        assert_eq!(index.line_col(src, cr_off + 1), LineCol::new(1, 6));

        // Mismatched multibyte source never panics in `line_col`, `line_range`, or `line_text`.
        let mismatched = "абв";
        let _ = index.line_col(mismatched, 1);
        let _ = index.line_col(mismatched, 100);
        assert!(index.line_range(mismatched, 2).is_none());
        assert!(index.line_text(mismatched, 2).is_none());

        // `Span::intersects` handles empty and inverted spans cleanly.
        assert!(Span::new(5, 5).intersects(Span::new(5, 5)));
        assert!(!Span::new(5, 5).intersects(Span::new(0, 10)));
        assert!(!Span::new(0, 10).intersects(Span::new(5, 5)));
        assert!(!Span::new(10, 5).intersects(Span::new(10, 5)));
        assert!(!Span::new(10, 5).intersects(Span::new(6, 8)));
    }
}

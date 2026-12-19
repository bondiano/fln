//! Flick line comments (`//`), doc comments (`///`), and nested block comments (`/* ... */`).

use core::error::Error;
use core::fmt;

/// Kind of Flick comment token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommentKind {
    /// Ordinary `// ...` line comment.
    Line,
    /// Documentation `/// ...` line comment (excluding `////...`).
    Doc,
    /// Nested `/* ... */` block comment.
    Block,
}

/// Error returned when scanning a block comment fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct CommentError {
    /// Byte offset where the unterminated `/*` began.
    pub start: usize,
}

impl fmt::Display for CommentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("unterminated block comment: missing `*/`")
    }
}

impl Error for CommentError {}

/// Scans a `//` or `///` comment starting at byte offset `start`.
///
/// Returns the exclusive end byte offset (stopping before `\n` or `\r\n`) and
/// the [`CommentKind`], or `None` if `src[start..]` does not start with `//`.
#[inline]
pub fn scan_line_comment(src: &str, start: usize) -> Option<(usize, CommentKind)> {
    let bytes = src.as_bytes();
    if bytes.get(start) != Some(&b'/') || bytes.get(start + 1) != Some(&b'/') {
        return None;
    }
    let kind = if bytes.get(start + 2) == Some(&b'/') && bytes.get(start + 3) != Some(&b'/') {
        CommentKind::Doc
    } else {
        CommentKind::Line
    };
    let mut pos = start + 2;
    while let Some(rel) = bytes[pos..].iter().position(|&b| b == b'\n' || b == b'\r') {
        let hit = pos + rel;
        if bytes[hit] == b'\n' || bytes.get(hit + 1) == Some(&b'\n') {
            return Some((hit, kind));
        }
        pos = hit + 1;
    }
    Some((bytes.len(), kind))
}

/// Scans a nested `/* ... */` block comment starting at byte offset `start`
/// with error recovery.
///
/// If the comment is closed, returns the exclusive end byte offset right after
/// the matching `*/`. If unterminated, invokes `on_error` with
/// [`CommentError`] pointing at `start` and returns `src.len()` so lossless
/// lexers emit a single `BlockComment` token covering the remainder of input.
/// If `src[start..]` does not begin with `/*`, invokes `on_error` and returns
/// `start`.
#[inline]
pub fn scan_block_comment_recover(
    src: &str,
    start: usize,
    mut on_error: impl FnMut(CommentError),
) -> usize {
    let bytes = src.as_bytes();
    if bytes.get(start) != Some(&b'/') || bytes.get(start + 1) != Some(&b'*') {
        on_error(CommentError { start });
        return start;
    }
    let mut pos = start + 2;
    let mut depth = 1_usize;
    while depth > 0 {
        let Some(rel) = bytes[pos..].iter().position(|&b| b == b'/' || b == b'*') else {
            pos = bytes.len();
            break;
        };
        pos += rel;
        let b = bytes[pos];
        let next = bytes.get(pos + 1).copied();
        if b == b'/' && next == Some(b'*') {
            depth += 1;
            pos += 2;
        } else if b == b'*' && next == Some(b'/') {
            depth -= 1;
            pos += 2;
        } else {
            pos += 1;
        }
    }
    if depth == 0 {
        pos
    } else {
        on_error(CommentError { start });
        src.len()
    }
}

/// Scans a nested `/* ... */` block comment starting at byte offset `start`.
///
/// Returns the exclusive end byte offset right after the matching `*/`.
///
/// # Errors
///
/// Returns [`CommentError`] if `src[start..]` does not start with `/*` or
/// reaches end of input without closing all nested `/*` delimiters.
pub fn scan_block_comment(src: &str, start: usize) -> Result<usize, CommentError> {
    let mut first_err = None;
    let end = scan_block_comment_recover(src, start, |err| {
        first_err.get_or_insert(err);
    });
    match first_err {
        Some(err) => Err(err),
        None => Ok(end),
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;
    use alloc::vec::Vec;

    use super::*;

    #[test]
    fn line_and_doc_comments() {
        assert_eq!(
            scan_line_comment("// hi\nnext", 0),
            Some((5, CommentKind::Line))
        );
        assert_eq!(
            scan_line_comment("/// doc\r\nnext", 0),
            Some((7, CommentKind::Doc))
        );
        assert_eq!(
            scan_line_comment("//// banner", 0),
            Some((11, CommentKind::Line))
        );
        assert_eq!(scan_line_comment("abc", 0), None);
    }

    #[test]
    fn nested_block_comments() {
        let src = "/* outer /* inner */ still */rest";
        let end = scan_block_comment(src, 0).expect("closed nested comment");
        assert_eq!(&src[end..], "rest");

        let unclosed = "/* outer /* inner */";
        let err = scan_block_comment(unclosed, 0).expect_err("unterminated");
        assert_eq!(err.start, 0);

        let mut errs = Vec::new();
        let rec_end = scan_block_comment_recover(unclosed, 0, |e| errs.push(e));
        assert_eq!(rec_end, unclosed.len());
        assert_eq!(errs, vec![CommentError { start: 0 }]);
    }
}

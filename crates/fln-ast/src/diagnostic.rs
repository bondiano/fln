//! Human-readable diagnostic snippet formatting for FLN syntax and decode errors.

use alloc::format;
use alloc::string::String;
use core::fmt::Write as _;

use crate::span::{LineIndex, Span, clamp_char_boundary};

/// Formats a diagnostic message with source location, highlighted line snippet,
/// and optional expected-label note.
pub fn render_diagnostic(
    source_name: &str,
    source: &str,
    span: Option<Span>,
    message: &str,
    expected: &[String],
) -> String {
    let mut out = String::new();
    let _ = write!(out, "error: {message}");

    if let Some(span) = span {
        let index = LineIndex::new(source);
        render_span_snippet(&mut out, source_name, source, &index, span);
    } else if !source_name.is_empty() {
        let _ = write!(out, "\n --> {source_name}");
    }

    if !expected.is_empty() {
        let _ = write!(out, "\n  = expected: {}", expected.join(", "));
    }

    out
}

/// Formats a diagnostic message reusing a precomputed [`LineIndex`] for `source`.
///
/// Prefer this over [`render_diagnostic`] when formatting many diagnostics
/// against the same document to avoid rebuilding the line index repeatedly.
pub fn render_diagnostic_with_index(
    source_name: &str,
    source: &str,
    index: &LineIndex,
    span: Option<Span>,
    message: &str,
    expected: &[String],
) -> String {
    let mut out = String::new();
    let _ = write!(out, "error: {message}");

    if let Some(span) = span {
        render_span_snippet(&mut out, source_name, source, index, span);
    } else if !source_name.is_empty() {
        let _ = write!(out, "\n --> {source_name}");
    }

    if !expected.is_empty() {
        let _ = write!(out, "\n  = expected: {}", expected.join(", "));
    }

    out
}

pub(crate) fn render_span_snippet(
    out: &mut String,
    source_name: &str,
    source: &str,
    index: &LineIndex,
    span: Span,
) {
    let start = clamp_char_boundary(source, span.start);
    let end = clamp_char_boundary(source, span.end).max(start);
    let start_lc = index.line_col(source, start);
    let line_num_str = format!("{}", start_lc.line);
    let gutter = line_num_str.len();

    let _ = write!(
        out,
        "\n{:width$}--> {source_name}:{}",
        "",
        start_lc,
        width = gutter
    );

    let Some(line_range) = index.line_range(source, start_lc.line) else {
        return;
    };
    let line_text = &source[line_range.clone()];
    let _ = write!(out, "\n{:width$} |", "", width = gutter);
    let _ = write!(out, "\n{line_num_str} | {line_text}");

    let col_offset = start_lc.column.saturating_sub(1);
    let highlight_end = end.min(line_range.end);
    let highlight_chars = if highlight_end > start {
        source[start..highlight_end].chars().count().max(1)
    } else {
        1
    };

    let _ = write!(
        out,
        "\n{:width$} | {:pad$}{}",
        "",
        "",
        "^".repeat(highlight_chars),
        width = gutter,
        pad = col_offset,
    );
}

#[cfg(test)]
mod tests {
    use alloc::borrow::ToOwned as _;

    use super::*;

    #[test]
    fn render_diagnostic_formats_caret_snippet_and_expected() {
        let src = "Config {\n  port = \"eighty\"\n}";
        let start = src.find("\"eighty\"").expect("quote");
        let rendered = render_diagnostic(
            "config.fln",
            src,
            Some(Span::new(start, start + 8)),
            "at port: Unexpected string",
            &["int".to_owned()],
        );
        let expected = "\
error: at port: Unexpected string
 --> config.fln:2:10
  |
2 |   port = \"eighty\"
  |          ^^^^^^^^
  = expected: int";
        assert_eq!(rendered, expected);
    }

    #[test]
    fn render_diagnostic_handles_eof_and_utf8_columns() {
        let src = "λ = ";
        let rendered = render_diagnostic(
            "utf8.fln",
            src,
            Some(Span::new(src.len(), src.len())),
            "unexpected end of input",
            &[],
        );
        assert!(rendered.contains("--> utf8.fln:1:5"), "{rendered}");
        assert!(rendered.contains("1 | λ = \n  |     ^"), "{rendered}");
    }
}

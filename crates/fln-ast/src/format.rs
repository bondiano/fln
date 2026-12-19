//! Comment-preserving FLN formatting and comment scanning utilities.
//!
//! [`format_text`], [`format_text_with_options`], and [`format_text_with_limits`]
//! format FLN source text with the Wadler-Lindig pretty printer while retaining
//! every `//`, `///`, and nested `/* ... */` comment in place.
//!
//! [`collect_comments`] and [`contains_comments`] scan comments using
//! `fln-literals` so tooling (such as `flick fmt` or linters) never needs a
//! hand-rolled string/comment scanner.

use alloc::borrow::ToOwned as _;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use fln_literals::{
    CommentKind, InterpolationMode, StringScanOutcome, char_literal_end, raw_string_hashes,
    scan_block_comment_recover, scan_line_comment, scan_raw_string_recover, scan_string_recover,
};

use crate::parser::{ParseError, ParseLimits, parse_spanned_with_comments};
use crate::printer::{
    Doc, INDENT_WIDTH, LayoutOptions, is_huggable_spanned, needs_parens_as_spanned_arg,
    pretty_spanned_text_with_options, spanned_leaf_doc,
};
use crate::span::Span;
use crate::spanned::{SpannedConstructor, SpannedField, SpannedValue, SpannedValueKind};

/// A comment token scanned from FLN source text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Comment {
    /// Lexical kind of the comment (`//`, `///`, or `/* ... */`).
    pub kind: CommentKind,
    /// Half-open UTF-8 byte span of the comment token in the source text.
    pub span: Span,
}

impl Comment {
    /// Returns the raw source slice of this comment (including `//`, `///`, or `/* ... */`).
    #[inline]
    pub fn text<'a>(&self, source: &'a str) -> &'a str {
        &source[self.span.range()]
    }
}

/// Scans `source` outside string, raw-string, and multi-line string literals
/// and returns all `//`, `///`, and nested `/* ... */` comments in source order.
pub fn collect_comments(source: &str) -> Vec<Comment> {
    let mut comments = Vec::new();
    scan_comments_inner(source, |comment| {
        comments.push(comment);
        true
    });
    comments
}

/// Returns `true` if `source` contains any `//`, `///`, or `/* ... */` comment
/// outside string, raw-string, and multi-line string literals.
pub fn contains_comments(source: &str) -> bool {
    let mut found = false;
    scan_comments_inner(source, |_| {
        found = true;
        false
    });
    found
}

fn scan_comments_inner(source: &str, mut on_comment: impl FnMut(Comment) -> bool) {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut pos = 0_usize;
    while pos < len {
        match bytes[pos] {
            b'/' if bytes.get(pos + 1) == Some(&b'/') => {
                let (end, kind) = scan_line_comment(source, pos).expect("starts with //");
                if !on_comment(Comment {
                    kind,
                    span: Span::new(pos, end),
                }) {
                    return;
                }
                pos = end;
            }
            b'/' if bytes.get(pos + 1) == Some(&b'*') => {
                let end = scan_block_comment_recover(source, pos, |_| {});
                if !on_comment(Comment {
                    kind: CommentKind::Block,
                    span: Span::new(pos, end),
                }) {
                    return;
                }
                pos = end;
            }
            b'\'' => {
                if let Some(end) = char_literal_end(source, pos) {
                    pos = end;
                } else {
                    pos += 1;
                }
            }
            b'"' => {
                pos = match scan_string_recover(source, pos, InterpolationMode::Reject, |_| {}) {
                    StringScanOutcome::Closed { end, .. } | StringScanOutcome::Hole { end } => end,
                };
            }
            b'r' if (pos == 0
                || !(bytes[pos - 1].is_ascii_alphanumeric() || bytes[pos - 1] == b'_'))
                && raw_string_hashes(source, pos).is_some() =>
            {
                pos = match scan_raw_string_recover(source, pos, |_| {}) {
                    StringScanOutcome::Closed { end, .. } | StringScanOutcome::Hole { end } => end,
                };
            }
            _ => pos += 1,
        }
    }
}

/// Formats an FLN document using default 80-column layout while preserving
/// source record field order, numeric suffixes, and all comments.
///
/// # Examples
///
/// ```
/// use fln_ast::format_text;
///
/// let src = "// App settings\nApp.Config {\n  // listening port\n  port = 8080\n}";
/// assert_eq!(format_text("config.fln", src)?, src);
/// # Ok::<(), fln_ast::ParseError>(())
/// ```
///
/// # Errors
///
/// Returns [`ParseError`] if `source` is not a valid single-expression FLN
/// document or exceeds [`ParseLimits::default`].
pub fn format_text(source_name: &str, source: &str) -> Result<String, ParseError> {
    format_text_with_options(source_name, source, LayoutOptions::default())
}

/// Formats an FLN document with custom [`LayoutOptions`] while preserving
/// source record field order, numeric suffixes, and all comments.
///
/// # Errors
///
/// Returns [`ParseError`] if `source` is not a valid FLN document or exceeds
/// [`ParseLimits::default`].
pub fn format_text_with_options(
    source_name: &str,
    source: &str,
    options: LayoutOptions,
) -> Result<String, ParseError> {
    format_text_with_limits(source_name, source, options, ParseLimits::default())
}

/// Formats an FLN document with custom [`LayoutOptions`] and [`ParseLimits`]
/// while preserving source record field order, numeric suffixes, and all
/// comments.
///
/// # Errors
///
/// Returns [`ParseError`] if `source` is not a valid FLN document or exceeds
/// `limits`.
pub fn format_text_with_limits(
    source_name: &str,
    source: &str,
    options: LayoutOptions,
    limits: ParseLimits,
) -> Result<String, ParseError> {
    let (spanned, comments) = parse_spanned_with_comments(source_name, source, limits)?;
    if comments.is_empty() {
        return Ok(pretty_spanned_text_with_options(&spanned, options));
    }
    let mut formatter = Formatter {
        source,
        comments: &comments,
        cursor: 0,
    };
    let doc = formatter.format_document(&spanned);
    debug_assert_eq!(
        formatter.cursor,
        comments.len(),
        "every comment in the document must be emitted"
    );
    Ok(doc.render(options))
}

struct Formatter<'src> {
    source: &'src str,
    comments: &'src [Comment],
    cursor: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrailingStyle {
    None,
    InlineBlock,
    EndOfLine,
}

impl<'src> Formatter<'src> {
    #[inline]
    fn peek(&self) -> Option<Comment> {
        self.comments.get(self.cursor).copied()
    }

    fn take_before(&mut self, offset: usize) -> Vec<Comment> {
        let mut out = Vec::new();
        while let Some(c) = self.peek() {
            if c.span.end <= offset {
                out.push(c);
                self.cursor += 1;
            } else {
                break;
            }
        }
        out
    }

    fn slice_in(&self, start: usize, end: usize) -> &'src [Comment] {
        let mut lo = self.cursor;
        while lo < self.comments.len() && self.comments[lo].span.end <= start {
            lo += 1;
        }
        let mut hi = lo;
        while hi < self.comments.len() && self.comments[hi].span.end <= end {
            hi += 1;
        }
        &self.comments[lo..hi]
    }

    fn format_document(&mut self, root: &SpannedValue) -> Doc {
        let leading = self.take_before(root.span.start);
        let root_doc = self.format_node(root, false);
        let body = if leading.is_empty() {
            root_doc
        } else {
            self.prepend_leading_breaking(&leading, None, root.span.start, root_doc)
        };
        let trailing = self.take_before(self.source.len());
        if trailing.is_empty() {
            return body;
        }
        let mut parts = vec![body];
        self.push_root_trailing_comments(&mut parts, &trailing, root.span.end);
        Doc::concat(parts)
    }

    fn push_root_trailing_comments(
        &self,
        parts: &mut Vec<Doc>,
        trailing: &[Comment],
        root_end: usize,
    ) {
        let mut prev_end = root_end;
        let mut prev_single_block = false;
        for (idx, &comment) in trailing.iter().enumerate() {
            let on_same_line = same_line(self.source, prev_end, comment.span.start);
            let inline = on_same_line && (idx == 0 || prev_single_block);
            if inline {
                parts.push(Doc::text(" "));
            } else {
                parts.push(Doc::HardLine);
                if has_blank_line(self.source, prev_end, comment.span.start) {
                    parts.push(Doc::HardLine);
                }
            }
            parts.push(comment_doc_with_mode(self.source, comment, inline));
            prev_end = comment.span.end;
            prev_single_block = is_single_line_block(self.source, comment);
        }
    }

    fn format_node(&mut self, node: &SpannedValue, wrap_parens: bool) -> Doc {
        if wrap_parens {
            return self.format_wrapped_arg(node);
        }
        match &node.kind {
            SpannedValueKind::Unit => self.format_unit(node.span),
            SpannedValueKind::Bool(_)
            | SpannedValueKind::Int { .. }
            | SpannedValueKind::BigInt { .. }
            | SpannedValueKind::Float { .. }
            | SpannedValueKind::Char { .. }
            | SpannedValueKind::String { .. } => self.format_leaf(node),
            SpannedValueKind::List(items) => {
                self.format_delimited_seq("[", "]", node.span, items, false)
            }
            SpannedValueKind::Tuple(items) => match items.as_slice() {
                [] => self.format_unit(node.span),
                [_] => self.format_delimited_seq("(", ")", node.span, items, true),
                _ => self.format_delimited_seq("(", ")", node.span, items, false),
            },
            SpannedValueKind::Record(fields) => self.format_record(node.span, fields),
            SpannedValueKind::Constructor(con) => self.format_constructor(node.span, con),
        }
    }

    fn format_wrapped_arg(&mut self, node: &SpannedValue) -> Doc {
        let (has_outer_break, inner) = self.format_node_for_parens(node);
        if has_outer_break {
            Doc::concat(vec![
                Doc::text("("),
                Doc::nest(INDENT_WIDTH, Doc::concat(vec![Doc::HardLine, inner])),
                Doc::HardLine,
                Doc::text(")"),
            ])
        } else {
            Doc::concat(vec![Doc::text("("), inner, Doc::text(")")])
        }
    }

    fn format_node_for_parens(&mut self, node: &SpannedValue) -> (bool, Doc) {
        match &node.kind {
            SpannedValueKind::Bool(_)
            | SpannedValueKind::Int { .. }
            | SpannedValueKind::BigInt { .. }
            | SpannedValueKind::Float { .. }
            | SpannedValueKind::Char { .. }
            | SpannedValueKind::String { .. } => {
                let leaf = spanned_leaf_doc(&node.kind);
                let interior = self.take_before(node.span.end);
                if interior.is_empty() {
                    return (false, leaf);
                }
                let (before, after) = split_leaf_comments(self.source, node.span, &interior);
                let has_break = interior
                    .iter()
                    .any(|&c| !is_single_line_block(self.source, c))
                    || self.has_trailing_line_break(&after);
                let mut parts = Vec::new();
                if !before.is_empty() {
                    let target = after
                        .first()
                        .map_or(node.span.end, |c| c.span.start)
                        .min(node.span.end);
                    self.push_leading_comments(&mut parts, &before, None, target);
                }
                parts.push(leaf);
                if !after.is_empty() {
                    self.push_inline_or_eol_comments(&mut parts, &after);
                }
                (has_break, Doc::concat(parts))
            }
            SpannedValueKind::Constructor(con) => {
                let head_start = con.path.first().unwrap_or(&con.name).span().start;
                let pre_head = self.take_before(head_start);
                let inner_con = self.format_constructor_body(con);
                let post_con = self.take_before(node.span.end);
                let has_break = pre_head
                    .iter()
                    .chain(&post_con)
                    .any(|&c| !is_single_line_block(self.source, c))
                    || self.has_trailing_line_break(&post_con);
                let mut parts = Vec::new();
                if !pre_head.is_empty() {
                    self.push_leading_comments(&mut parts, &pre_head, None, head_start);
                }
                parts.push(inner_con);
                if !post_con.is_empty() {
                    self.push_inline_or_eol_comments(&mut parts, &post_con);
                }
                (has_break, Doc::concat(parts))
            }
            _ => (false, self.format_node(node, false)),
        }
    }

    fn format_unit(&mut self, span: Span) -> Doc {
        let interior = self.take_before(span.end);
        if interior.is_empty() {
            return Doc::text("()");
        }
        self.format_empty_delimited("(", ")", span.start + 1, &interior)
    }

    fn format_leaf(&mut self, node: &SpannedValue) -> Doc {
        let leaf = spanned_leaf_doc(&node.kind);
        let interior = self.take_before(node.span.end);
        if interior.is_empty() {
            return leaf;
        }
        let (before, after) = split_leaf_comments(self.source, node.span, &interior);
        let after_needs_parens = self.has_trailing_line_break(&after);
        let mut parts = Vec::new();
        if !before.is_empty() {
            let target = after
                .first()
                .map_or(node.span.end, |c| c.span.start)
                .min(node.span.end);
            self.push_leading_comments(&mut parts, &before, None, target);
        }
        parts.push(leaf);
        if !after.is_empty() {
            self.push_inline_or_eol_comments(&mut parts, &after);
        }
        if after_needs_parens {
            Doc::concat(vec![
                Doc::text("("),
                Doc::nest(
                    INDENT_WIDTH,
                    Doc::concat(vec![Doc::HardLine, Doc::concat(parts)]),
                ),
                Doc::HardLine,
                Doc::text(")"),
            ])
        } else {
            Doc::concat(parts)
        }
    }

    fn format_empty_delimited(
        &self,
        open: &'static str,
        close: &'static str,
        open_end: usize,
        comments: &[Comment],
    ) -> Doc {
        let all_inline_block = comments.len() == 1
            && is_single_line_block(self.source, comments[0])
            && same_line(self.source, open_end, comments[0].span.start);
        if all_inline_block {
            return Doc::concat(vec![
                Doc::text(open),
                Doc::text(" "),
                comment_doc(self.source, comments[0]),
                Doc::text(" "),
                Doc::text(close),
            ]);
        }
        let mut inner = vec![Doc::HardLine];
        for (idx, &c) in comments.iter().enumerate() {
            if idx > 0 {
                let prev = comments[idx - 1];
                inner.push(Doc::HardLine);
                if has_blank_line(self.source, prev.span.end, c.span.start) {
                    inner.push(Doc::HardLine);
                }
            }
            inner.push(comment_doc(self.source, c));
        }
        Doc::concat(vec![
            Doc::text(open),
            Doc::nest(INDENT_WIDTH, Doc::concat(inner)),
            Doc::HardLine,
            Doc::text(close),
        ])
    }

    fn format_delimited_seq(
        &mut self,
        open: &'static str,
        close: &'static str,
        span: Span,
        items: &[SpannedValue],
        trailing_flat_comma: bool,
    ) -> Doc {
        let open_byte = open.as_bytes()[0];
        let close_byte = close.as_bytes()[0];
        let interior_slice = self.slice_in(span.start, span.end);
        let open_pos = if open_byte == b'(' {
            span.start
        } else {
            find_byte_outside_comments(self.source, span.start, span.end, open_byte, interior_slice)
                .unwrap_or(span.start)
        };
        let close_pos = if close_byte == b')' {
            span.end.saturating_sub(1)
        } else {
            rfind_byte_outside_comments(
                self.source,
                span.start,
                span.end,
                close_byte,
                interior_slice,
            )
            .unwrap_or_else(|| span.end.saturating_sub(1))
        };

        let pre_open = self.take_before(open_pos);
        let body = if items.is_empty() {
            let interior = self.take_before(close_pos);
            if interior.is_empty() {
                Doc::text(if open == "[" { "[]" } else { "()" })
            } else {
                self.format_empty_delimited(open, close, open_pos + 1, &interior)
            }
        } else {
            self.format_non_empty_seq(open, close, open_pos, close_pos, items, trailing_flat_comma)
        };
        let post_close = self.take_before(span.end);
        self.wrap_outer_comments(&pre_open, open_pos, body, &post_close)
    }

    fn format_non_empty_seq(
        &mut self,
        open: &'static str,
        close: &'static str,
        open_pos: usize,
        close_pos: usize,
        items: &[SpannedValue],
        trailing_flat_comma: bool,
    ) -> Doc {
        let mut inner = Vec::with_capacity(items.len() * 3);
        let mut needs_break = false;
        inner.push(Doc::line_or("", ""));

        let mut prev_trailing_style = TrailingStyle::None;
        let mut prev_end = open_pos + 1;

        for (idx, item) in items.iter().enumerate() {
            let leading = self.take_before(item.span.start);
            if idx > 0 {
                match prev_trailing_style {
                    TrailingStyle::EndOfLine => {
                        inner.push(Doc::HardLine);
                    }
                    TrailingStyle::None | TrailingStyle::InlineBlock => {
                        if leading.is_empty() || self.is_inline_leading(&leading, item.span.start) {
                            inner.push(Doc::line_or(", ", ","));
                        } else {
                            inner.push(Doc::text(","));
                            inner.push(Doc::HardLine);
                            needs_break = true;
                        }
                    }
                }
            }
            if !leading.is_empty() {
                if !self.is_inline_leading(&leading, item.span.start) {
                    needs_break = true;
                }
                let anchor = (idx > 0).then_some(prev_end);
                self.push_leading_comments(&mut inner, &leading, anchor, item.span.start);
            }

            inner.push(self.format_node(item, false));

            let next_start = items.get(idx + 1).map_or(close_pos, |next| next.span.start);
            let (before_comma, after_comma, trailing_end) =
                self.take_seq_trailing(item.span.end, next_start);
            prev_end = trailing_end;

            if !before_comma.is_empty() {
                self.push_inline_or_eol_comments(&mut inner, &before_comma);
            }

            if !after_comma.is_empty() {
                needs_break = true;
                inner.push(Doc::text(","));
                self.push_inline_or_eol_comments(&mut inner, &after_comma);
                prev_trailing_style = TrailingStyle::EndOfLine;
            } else if !before_comma.is_empty() {
                prev_trailing_style = TrailingStyle::InlineBlock;
            } else {
                prev_trailing_style = TrailingStyle::None;
            }
        }

        let after_last = self.take_before(close_pos);
        let close_sep = if !after_last.is_empty() {
            needs_break = true;
            if prev_trailing_style != TrailingStyle::EndOfLine {
                inner.push(Doc::text(","));
            }
            inner.push(Doc::HardLine);
            self.push_trailing_block_comments(&mut inner, &after_last, prev_end);
            Doc::HardLine
        } else if prev_trailing_style == TrailingStyle::EndOfLine {
            Doc::HardLine
        } else if trailing_flat_comma {
            Doc::line_or(",", ",")
        } else {
            Doc::line_or("", ",")
        };

        if needs_break {
            inner[0] = Doc::HardLine;
        }

        Doc::group(Doc::concat(vec![
            Doc::text(open),
            Doc::nest(INDENT_WIDTH, Doc::concat(inner)),
            close_sep,
            Doc::text(close),
        ]))
    }

    fn take_seq_trailing(
        &mut self,
        item_end: usize,
        next_start: usize,
    ) -> (Vec<Comment>, Vec<Comment>, usize) {
        let gap = self.slice_in(item_end, next_start);
        let comma_pos = find_byte_outside_comments(self.source, item_end, next_start, b',', gap);
        let mut before_comma = Vec::new();
        let mut after_comma = Vec::new();
        let mut anchor = item_end;

        while let Some(c) = self.peek() {
            if c.span.end > next_start || !same_line(self.source, anchor, c.span.start) {
                break;
            }
            let single_block = is_single_line_block(self.source, c);
            let before_sep = comma_pos.is_some_and(|p| c.span.end <= p);
            if single_block && before_sep && after_comma.is_empty() {
                before_comma.push(c);
                anchor = c.span.end;
                self.cursor += 1;
            } else if !single_block || !same_line(self.source, c.span.end, next_start) {
                after_comma.push(c);
                anchor = c.span.end;
                self.cursor += 1;
            } else {
                break;
            }
        }
        (before_comma, after_comma, anchor)
    }

    fn format_record(&mut self, span: Span, fields: &[SpannedField]) -> Doc {
        let interior_slice = self.slice_in(span.start, span.end);
        let open_pos =
            find_byte_outside_comments(self.source, span.start, span.end, b'{', interior_slice)
                .unwrap_or(span.start);
        let close_pos =
            rfind_byte_outside_comments(self.source, span.start, span.end, b'}', interior_slice)
                .unwrap_or_else(|| span.end.saturating_sub(1));

        let pre_open = self.take_before(open_pos);
        let body = if fields.is_empty() {
            let interior = self.take_before(close_pos);
            if interior.is_empty() {
                Doc::text("{}")
            } else {
                self.format_empty_delimited("{", "}", open_pos + 1, &interior)
            }
        } else {
            self.format_non_empty_record(open_pos, close_pos, fields)
        };
        let post_close = self.take_before(span.end);
        self.wrap_outer_comments(&pre_open, open_pos, body, &post_close)
    }

    fn format_non_empty_record(
        &mut self,
        open_pos: usize,
        close_pos: usize,
        fields: &[SpannedField],
    ) -> Doc {
        let mut entries = Vec::with_capacity(fields.len() * 3);
        let mut needs_break = false;
        entries.push(Doc::line_or(" ", ""));

        let mut prev_trailing_style = TrailingStyle::None;
        let mut prev_end = open_pos + 1;

        for (idx, field) in fields.iter().enumerate() {
            let leading = self.take_before(field.span.start);
            if idx > 0 {
                match prev_trailing_style {
                    TrailingStyle::EndOfLine => entries.push(Doc::HardLine),
                    TrailingStyle::None | TrailingStyle::InlineBlock => {
                        if leading.is_empty() || self.is_inline_leading(&leading, field.span.start)
                        {
                            entries.push(Doc::line_or("; ", ""));
                        } else {
                            entries.push(Doc::HardLine);
                            needs_break = true;
                        }
                    }
                }
            }
            if !leading.is_empty() {
                if !self.is_inline_leading(&leading, field.span.start) {
                    needs_break = true;
                }
                let anchor = (idx > 0).then_some(prev_end);
                self.push_leading_comments_with_sep(
                    &mut entries,
                    &leading,
                    anchor,
                    field.span.start,
                    Doc::Line,
                );
            }

            entries.push(self.format_record_field(field));

            let next_start = fields
                .get(idx + 1)
                .map_or(close_pos, |next| next.span.start);
            let (trailing, style, trailing_end) =
                self.take_record_trailing(field.span.end, next_start);
            prev_end = trailing_end;
            prev_trailing_style = style;

            if !trailing.is_empty() {
                if style == TrailingStyle::EndOfLine {
                    needs_break = true;
                }
                self.push_inline_or_eol_comments(&mut entries, &trailing);
            }
        }

        let after_last = self.take_before(close_pos);
        let close_sep = if !after_last.is_empty() {
            needs_break = true;
            entries.push(Doc::HardLine);
            self.push_trailing_block_comments(&mut entries, &after_last, prev_end);
            Doc::HardLine
        } else if prev_trailing_style == TrailingStyle::EndOfLine {
            Doc::HardLine
        } else {
            Doc::line_or(" ", "")
        };

        if needs_break {
            entries[0] = Doc::HardLine;
        }

        Doc::group(Doc::concat(vec![
            Doc::text("{"),
            Doc::nest(INDENT_WIDTH, Doc::concat(entries)),
            close_sep,
            Doc::text("}"),
        ]))
    }

    fn format_record_field(&mut self, field: &SpannedField) -> Doc {
        let name = field.name.get_ref().as_str();
        let gap = self.slice_in(field.name.span().end, field.value.span.start);
        let eq_pos = find_byte_outside_comments(
            self.source,
            field.name.span().end,
            field.value.span.start,
            b'=',
            gap,
        )
        .unwrap_or(field.name.span().end);

        let before_eq = self.take_before(eq_pos);
        let after_eq = self.take_before(field.value.span.start);
        let value_has_leading_break = self.value_starts_with_break_comment(&field.value);
        let value_doc = self.format_node(&field.value, false);

        if before_eq.is_empty() && after_eq.is_empty() && !value_has_leading_break {
            return Doc::concat(vec![Doc::text(format!("{name} = ")), value_doc]);
        }

        let before_eq_multiline =
            !before_eq.is_empty() && !self.is_inline_leading(&before_eq, eq_pos);
        let rhs_needs_indent = value_has_leading_break
            || (!after_eq.is_empty() && !self.is_inline_leading(&after_eq, field.value.span.start));

        if before_eq_multiline {
            let mut nested = vec![Doc::HardLine];
            self.push_leading_comments_with_sep(
                &mut nested,
                &before_eq,
                None,
                eq_pos,
                Doc::HardLine,
            );
            nested.push(Doc::text("="));
            if rhs_needs_indent {
                nested.push(Doc::HardLine);
                if after_eq.is_empty() {
                    nested.push(value_doc);
                } else {
                    nested.push(self.prepend_leading_breaking(
                        &after_eq,
                        None,
                        field.value.span.start,
                        value_doc,
                    ));
                }
            } else {
                nested.push(Doc::text(" "));
                if !after_eq.is_empty() {
                    self.push_leading_comments(
                        &mut nested,
                        &after_eq,
                        None,
                        field.value.span.start,
                    );
                }
                nested.push(value_doc);
            }
            return Doc::concat(vec![
                Doc::text(name),
                Doc::nest(INDENT_WIDTH, Doc::concat(nested)),
            ]);
        }

        let mut parts = vec![Doc::text(name)];
        if before_eq.is_empty() {
            parts.push(Doc::text(" ="));
        } else {
            parts.push(Doc::text(" "));
            self.push_leading_comments(&mut parts, &before_eq, None, eq_pos);
            parts.push(Doc::text("="));
        }

        if rhs_needs_indent {
            let rhs_body = if after_eq.is_empty() {
                value_doc
            } else {
                self.prepend_leading_breaking(&after_eq, None, field.value.span.start, value_doc)
            };
            parts.push(Doc::nest(
                INDENT_WIDTH,
                Doc::concat(vec![Doc::HardLine, rhs_body]),
            ));
        } else {
            parts.push(Doc::text(" "));
            if !after_eq.is_empty() {
                self.push_leading_comments(&mut parts, &after_eq, None, field.value.span.start);
            }
            parts.push(value_doc);
        }

        Doc::concat(parts)
    }

    fn value_starts_with_break_comment(&self, value: &SpannedValue) -> bool {
        let Some(first) = self.peek() else {
            return false;
        };
        if first.span.end > value.span.end {
            return false;
        }
        match &value.kind {
            SpannedValueKind::Unit | SpannedValueKind::Tuple(_) => false,
            SpannedValueKind::Bool(_)
            | SpannedValueKind::Int { .. }
            | SpannedValueKind::BigInt { .. }
            | SpannedValueKind::Float { .. }
            | SpannedValueKind::Char { .. }
            | SpannedValueKind::String { .. } => {
                let interior = self.slice_in(value.span.start, value.span.end);
                let (before, after) = split_leaf_comments(self.source, value.span, interior);
                let keeps_parens = self.has_trailing_line_break(&after);
                !keeps_parens
                    && before
                        .iter()
                        .any(|&c| !is_single_line_block(self.source, c))
            }
            SpannedValueKind::List(_) | SpannedValueKind::Record(_) => {
                let (open_byte, close_byte) = if matches!(value.kind, SpannedValueKind::List(_)) {
                    (b'[', b']')
                } else {
                    (b'{', b'}')
                };
                let interior = self.slice_in(value.span.start, value.span.end);
                let open = find_byte_outside_comments(
                    self.source,
                    value.span.start,
                    value.span.end,
                    open_byte,
                    interior,
                )
                .unwrap_or(value.span.start);
                let close = rfind_byte_outside_comments(
                    self.source,
                    value.span.start,
                    value.span.end,
                    close_byte,
                    interior,
                )
                .unwrap_or_else(|| value.span.end.saturating_sub(1));
                let post_start = interior.partition_point(|c| c.span.start <= close);
                let keeps_parens = self.has_trailing_line_break(&interior[post_start..]);
                !keeps_parens && first.span.end <= open && !is_single_line_block(self.source, first)
            }
            SpannedValueKind::Constructor(con) => {
                let head_start = con.path.first().unwrap_or(&con.name).span().start;
                let body_end = con
                    .args
                    .last()
                    .map_or_else(|| con.name.span().end, |a| a.span.end);
                let interior = self.slice_in(value.span.start, value.span.end);
                let post_start = interior.partition_point(|c| c.span.start < body_end);
                let keeps_parens = self.has_trailing_line_break(&interior[post_start..]);
                !keeps_parens
                    && first.span.end <= head_start
                    && !is_single_line_block(self.source, first)
            }
        }
    }

    fn take_record_trailing(
        &mut self,
        field_end: usize,
        next_start: usize,
    ) -> (Vec<Comment>, TrailingStyle, usize) {
        let gap = self.slice_in(field_end, next_start);
        let semi_pos = find_byte_outside_comments(self.source, field_end, next_start, b';', gap);
        let mut out = Vec::new();
        let mut style = TrailingStyle::None;
        let mut anchor = field_end;

        while let Some(c) = self.peek() {
            if c.span.end > next_start || !same_line(self.source, anchor, c.span.start) {
                break;
            }
            let single_block = is_single_line_block(self.source, c);
            let before_semi = semi_pos.is_none_or(|p| c.span.end <= p);
            if single_block && before_semi && same_line(self.source, c.span.end, next_start) {
                out.push(c);
                if style == TrailingStyle::None {
                    style = TrailingStyle::InlineBlock;
                }
                anchor = c.span.end;
                self.cursor += 1;
            } else if !single_block || !same_line(self.source, c.span.end, next_start) {
                out.push(c);
                style = TrailingStyle::EndOfLine;
                anchor = c.span.end;
                self.cursor += 1;
            } else {
                break;
            }
        }
        (out, style, anchor)
    }

    fn format_constructor(&mut self, span: Span, con: &SpannedConstructor) -> Doc {
        let head_start = con.path.first().unwrap_or(&con.name).span().start;
        let pre_head = self.take_before(head_start);
        let con_doc = self.format_constructor_body(con);
        let post_con = self.take_before(span.end);
        self.wrap_outer_comments(&pre_head, head_start, con_doc, &post_con)
    }

    fn format_constructor_body(&mut self, con: &SpannedConstructor) -> Doc {
        let head_doc = Doc::text(con.full_name());
        if con.args.is_empty() {
            return head_doc;
        }

        let last_idx = con.args.len() - 1;
        let last_arg = &con.args[last_idx];
        let hugs_last = is_huggable_spanned(last_arg)
            && !self.value_starts_with_break_comment(last_arg)
            && !self.has_comments_between(
                if last_idx == 0 {
                    con.name.span().end
                } else {
                    con.args[last_idx - 1].span.end
                },
                last_arg.span.start,
            );

        let mut tail = Vec::with_capacity(con.args.len() * 3);
        let mut prev_end = con.name.span().end;
        let mut prev_eol = false;

        for (idx, arg) in con.args.iter().enumerate() {
            let leading = self.take_before(arg.span.start);
            if prev_eol {
                tail.push(Doc::HardLine);
            } else if leading.is_empty() || self.is_inline_leading(&leading, arg.span.start) {
                tail.push(Doc::Line);
            } else {
                tail.push(Doc::HardLine);
            }
            if !leading.is_empty() {
                let anchor = (idx > 0).then_some(prev_end);
                self.push_leading_comments(&mut tail, &leading, anchor, arg.span.start);
            }

            let rendered = self.format_node(arg, needs_parens_as_spanned_arg(arg));
            if idx == last_idx && hugs_last {
                tail.push(Doc::next_break_fits(rendered));
            } else {
                tail.push(rendered);
            }

            if idx < last_idx {
                let next_start = con.args[idx + 1].span.start;
                let (trailing, style, end_pos) = self.take_arg_trailing(arg.span.end, next_start);
                prev_end = end_pos;
                prev_eol = style == TrailingStyle::EndOfLine;
                if !trailing.is_empty() {
                    self.push_inline_or_eol_comments(&mut tail, &trailing);
                }
            } else {
                prev_end = arg.span.end;
                prev_eol = false;
            }
        }

        let con_doc = Doc::group(Doc::concat(vec![
            head_doc,
            Doc::nest_if_broken(INDENT_WIDTH, Doc::concat(tail)),
        ]));
        if hugs_last {
            Doc::disable_next_break_fits(con_doc)
        } else {
            con_doc
        }
    }

    fn has_comments_between(&self, start: usize, end: usize) -> bool {
        !self.slice_in(start, end).is_empty()
    }

    fn take_arg_trailing(
        &mut self,
        arg_end: usize,
        next_start: usize,
    ) -> (Vec<Comment>, TrailingStyle, usize) {
        let mut out = Vec::new();
        let mut style = TrailingStyle::None;
        let mut anchor = arg_end;
        while let Some(c) = self.peek() {
            if c.span.end > next_start || !same_line(self.source, anchor, c.span.start) {
                break;
            }
            let single_block = is_single_line_block(self.source, c);
            if !single_block || !same_line(self.source, c.span.end, next_start) {
                out.push(c);
                style = TrailingStyle::EndOfLine;
                anchor = c.span.end;
                self.cursor += 1;
            } else {
                break;
            }
        }
        (out, style, anchor)
    }

    fn wrap_outer_comments(
        &self,
        pre: &[Comment],
        body_start: usize,
        body: Doc,
        post: &[Comment],
    ) -> Doc {
        if pre.is_empty() && post.is_empty() {
            return body;
        }
        let post_needs_parens = self.has_trailing_line_break(post);
        let body_with_post = if post.is_empty() {
            body
        } else {
            let mut parts = vec![body];
            self.push_inline_or_eol_comments(&mut parts, post);
            Doc::concat(parts)
        };
        let combined = if pre.is_empty() {
            body_with_post
        } else {
            self.prepend_leading_breaking(pre, None, body_start, body_with_post)
        };
        if post_needs_parens {
            Doc::concat(vec![
                Doc::text("("),
                Doc::nest(INDENT_WIDTH, Doc::concat(vec![Doc::HardLine, combined])),
                Doc::HardLine,
                Doc::text(")"),
            ])
        } else {
            combined
        }
    }

    fn is_inline_leading(&self, comments: &[Comment], target_start: usize) -> bool {
        comments
            .iter()
            .all(|&c| is_single_line_block(self.source, c))
            && comments
                .last()
                .is_some_and(|c| same_line(self.source, c.span.end, target_start))
    }

    fn prepend_leading_breaking(
        &self,
        comments: &[Comment],
        prev_anchor: Option<usize>,
        target_start: usize,
        target: Doc,
    ) -> Doc {
        let last_inline = comments.last().is_some_and(|&c| {
            is_single_line_block(self.source, c) && same_line(self.source, c.span.end, target_start)
        });
        if !last_inline {
            let mut parts = Vec::new();
            self.push_leading_comments(&mut parts, comments, prev_anchor, target_start);
            parts.push(target);
            return Doc::concat(parts);
        }

        let mut run_start = comments.len() - 1;
        while run_start > 0 {
            let prev = comments[run_start - 1];
            let curr = comments[run_start];
            if is_single_line_block(self.source, prev)
                && same_line(self.source, prev.span.end, curr.span.start)
            {
                run_start -= 1;
            } else {
                break;
            }
        }

        let mut parts = Vec::new();
        if run_start > 0 {
            let prefix = &comments[..run_start];
            let inline_start = comments[run_start].span.start;
            self.push_leading_comments(&mut parts, prefix, prev_anchor, inline_start);
        } else if let Some(prev) = prev_anchor
            && has_blank_line(self.source, prev, comments[0].span.start)
        {
            parts.push(Doc::HardLine);
        }

        let inline_run = &comments[run_start..];
        let mut group_parts = Vec::with_capacity(inline_run.len() * 2 + 1);
        for (idx, &c) in inline_run.iter().enumerate() {
            if idx > 0 {
                group_parts.push(Doc::text(" "));
            }
            group_parts.push(comment_doc(self.source, c));
        }
        group_parts.push(Doc::Line);
        group_parts.push(target);
        parts.push(Doc::group(Doc::concat(group_parts)));
        Doc::concat(parts)
    }

    fn push_leading_comments(
        &self,
        parts: &mut Vec<Doc>,
        comments: &[Comment],
        prev_anchor: Option<usize>,
        target_start: usize,
    ) {
        self.push_leading_comments_with_sep(
            parts,
            comments,
            prev_anchor,
            target_start,
            Doc::text(" "),
        );
    }

    fn push_leading_comments_with_sep(
        &self,
        parts: &mut Vec<Doc>,
        comments: &[Comment],
        prev_anchor: Option<usize>,
        target_start: usize,
        inline_sep: Doc,
    ) {
        for (idx, &c) in comments.iter().enumerate() {
            if idx == 0 {
                if let Some(prev) = prev_anchor
                    && has_blank_line(self.source, prev, c.span.start)
                {
                    parts.push(Doc::HardLine);
                }
            } else {
                let prev = comments[idx - 1];
                if is_single_line_block(self.source, prev)
                    && same_line(self.source, prev.span.end, c.span.start)
                {
                    parts.push(Doc::text(" "));
                } else {
                    parts.push(Doc::HardLine);
                    if has_blank_line(self.source, prev.span.end, c.span.start) {
                        parts.push(Doc::HardLine);
                    }
                }
            }
            parts.push(comment_doc(self.source, c));
        }

        if let Some(&last) = comments.last() {
            if is_single_line_block(self.source, last)
                && same_line(self.source, last.span.end, target_start)
            {
                parts.push(inline_sep);
            } else {
                parts.push(Doc::HardLine);
                if has_blank_line(self.source, last.span.end, target_start) {
                    parts.push(Doc::HardLine);
                }
            }
        }
    }

    fn push_trailing_block_comments(
        &self,
        parts: &mut Vec<Doc>,
        comments: &[Comment],
        prev_anchor: usize,
    ) {
        for (idx, &c) in comments.iter().enumerate() {
            if idx == 0 {
                if has_blank_line(self.source, prev_anchor, c.span.start) {
                    parts.push(Doc::HardLine);
                }
            } else {
                let prev = comments[idx - 1];
                if is_single_line_block(self.source, prev)
                    && same_line(self.source, prev.span.end, c.span.start)
                {
                    parts.push(Doc::text(" "));
                } else {
                    parts.push(Doc::HardLine);
                    if has_blank_line(self.source, prev.span.end, c.span.start) {
                        parts.push(Doc::HardLine);
                    }
                }
            }
            parts.push(comment_doc(self.source, c));
        }
    }

    fn has_trailing_line_break(&self, comments: &[Comment]) -> bool {
        if comments.iter().any(|c| c.kind != CommentKind::Block) {
            return true;
        }
        for pair in comments.windows(2) {
            if !is_single_line_block(self.source, pair[0])
                || !same_line(self.source, pair[0].span.end, pair[1].span.start)
            {
                return true;
            }
        }
        false
    }

    fn push_inline_or_eol_comments(&self, parts: &mut Vec<Doc>, comments: &[Comment]) {
        let mut inline_after_expr = true;
        for (idx, &c) in comments.iter().enumerate() {
            if idx == 0 {
                parts.push(Doc::text(" "));
            } else {
                let prev = comments[idx - 1];
                if is_single_line_block(self.source, prev)
                    && same_line(self.source, prev.span.end, c.span.start)
                {
                    parts.push(Doc::text(" "));
                } else {
                    parts.push(Doc::HardLine);
                    if has_blank_line(self.source, prev.span.end, c.span.start) {
                        parts.push(Doc::HardLine);
                    }
                    inline_after_expr = false;
                }
            }
            parts.push(comment_doc_with_mode(self.source, c, inline_after_expr));
        }
    }
}

fn split_leaf_comments(
    source: &str,
    span: Span,
    comments: &[Comment],
) -> (Vec<Comment>, Vec<Comment>) {
    let bytes = source.as_bytes();
    if bytes.get(span.start) != Some(&b'(') {
        return (comments.to_vec(), Vec::new());
    }
    let token_start = first_non_paren_token_byte(source, span, comments);
    let mut before = Vec::new();
    let mut after = Vec::new();
    for &c in comments {
        if c.span.end <= token_start {
            before.push(c);
        } else {
            after.push(c);
        }
    }
    (before, after)
}

fn first_non_paren_token_byte(source: &str, span: Span, comments: &[Comment]) -> usize {
    let bytes = source.as_bytes();
    let mut pos = span.start;
    let mut c_idx = 0_usize;
    while pos < span.end {
        if c_idx < comments.len() && pos >= comments[c_idx].span.start {
            pos = comments[c_idx].span.end;
            c_idx += 1;
            continue;
        }
        match bytes[pos] {
            b' ' | b'\n' | b'\r' | b'\t' | b'(' => pos += 1,
            _ => return pos,
        }
    }
    span.end
}

fn comment_doc(source: &str, comment: Comment) -> Doc {
    comment_doc_with_mode(source, comment, false)
}

fn comment_doc_with_mode(source: &str, comment: Comment, inline_after_expr: bool) -> Doc {
    let raw = comment.text(source);
    match comment.kind {
        CommentKind::Line | CommentKind::Doc => Doc::text(raw.trim_end_matches([' ', '\r'])),
        CommentKind::Block => {
            if !raw.as_bytes().contains(&b'\n') {
                return Doc::text(raw);
            }
            let normalized = if raw.as_bytes().contains(&b'\r') {
                raw.replace("\r\n", "\n")
            } else {
                raw.to_owned()
            };
            let mut lines = normalized.split('\n');
            let first = lines.next().unwrap_or("");
            let rest: Vec<&str> = lines.collect();
            let is_blank = |line: &str| line.bytes().all(|b| b == b' ' || b == b'\r');
            let min_cont_indent = rest
                .iter()
                .filter(|line| !is_blank(line))
                .map(|line| line.bytes().take_while(|&b| b == b' ').count())
                .min()
                .unwrap_or(0);
            // Inline multi-line block comments can follow a multi-line raw string whose closing
            // delimiter sits at an arbitrary column unrelated to the current printer indent.
            // Stripping `min_cont_indent` preserves relative indentation between continuation
            // lines while guaranteeing idempotency across repeated formatting passes.
            let strip = if inline_after_expr {
                min_cont_indent
            } else {
                line_indent_at(source, comment.span.start).min(min_cont_indent)
            };

            let mut parts = Vec::with_capacity(rest.len() * 2 + 1);
            parts.push(Doc::text(first.trim_end_matches([' ', '\r'])));
            for line in rest {
                parts.push(Doc::HardLine);
                if !is_blank(line) {
                    let trimmed = line
                        .get(strip..)
                        .unwrap_or(line)
                        .trim_end_matches([' ', '\r']);
                    parts.push(Doc::text(trimmed));
                }
            }
            Doc::concat(parts)
        }
    }
}

#[inline]
fn line_indent_at(source: &str, offset: usize) -> usize {
    let bytes = source.as_bytes();
    let line_start = bytes[..offset]
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |i| i + 1);
    bytes[line_start..offset]
        .iter()
        .take_while(|&&b| b == b' ')
        .count()
}

#[inline]
fn is_single_line_block(source: &str, comment: Comment) -> bool {
    comment.kind == CommentKind::Block && !comment.text(source).as_bytes().contains(&b'\n')
}

#[inline]
fn same_line(source: &str, start: usize, end: usize) -> bool {
    if start >= end {
        return true;
    }
    !source.as_bytes()[start..end].contains(&b'\n')
}

#[inline]
fn has_blank_line(source: &str, start: usize, end: usize) -> bool {
    if start >= end {
        return false;
    }
    let mut newlines = 0_usize;
    for &b in &source.as_bytes()[start..end] {
        if b == b'\n' {
            newlines += 1;
            if newlines >= 2 {
                return true;
            }
        }
    }
    false
}

fn find_byte_outside_comments(
    source: &str,
    start: usize,
    end: usize,
    target: u8,
    comments: &[Comment],
) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut pos = start;
    for c in comments {
        if c.span.start > pos {
            let chunk_end = c.span.start.min(end);
            if let Some(rel) = bytes[pos..chunk_end].iter().position(|&b| b == target) {
                return Some(pos + rel);
            }
        }
        pos = pos.max(c.span.end);
        if pos >= end {
            return None;
        }
    }
    if pos < end {
        bytes[pos..end]
            .iter()
            .position(|&b| b == target)
            .map(|rel| pos + rel)
    } else {
        None
    }
}

fn rfind_byte_outside_comments(
    source: &str,
    start: usize,
    end: usize,
    target: u8,
    comments: &[Comment],
) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut pos = end;
    for c in comments.iter().rev() {
        if c.span.end < pos {
            let chunk_start = c.span.end.max(start);
            if let Some(rel) = bytes[chunk_start..pos].iter().rposition(|&b| b == target) {
                return Some(chunk_start + rel);
            }
        }
        pos = pos.min(c.span.start);
        if pos <= start {
            return None;
        }
    }
    if pos > start {
        bytes[start..pos]
            .iter()
            .rposition(|&b| b == target)
            .map(|rel| start + rel)
    } else {
        None
    }
}

//! Layout-aware recursive-descent FLN lexer and parser.
//!
//! Accepts a strict data subset of Flick's expression grammar: unit `()`,
//! booleans, Flick numbers and `BigInt`s, single-line/raw/multi-line strings
//! without interpolation, lists `[...]`, 1-tuples `(a,)` and multi-element
//! tuples `(a, b)`, layout-aligned or semicolon-separated records
//! `{ f = v; ... }`, and qualified constructor applications `Mod.Con arg1 arg2`.

use alloc::borrow::ToOwned as _;
use alloc::collections::BTreeMap;
#[cfg(not(feature = "std"))]
use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::error::Error;
use core::fmt;
use core::mem;
#[cfg(feature = "std")]
use std::collections::HashSet;

use fln_literals::{
    CommentKind, InterpolationMode, Keyword, NumSuffix, NumberKind, Radix, StringScanOutcome,
    StringStyle, bigint_digits, bigint_to_decimal, decode_char, decode_string, escape_char,
    float32_value, is_numbered_placeholder, number_value, raw_string_hashes,
    scan_block_comment_recover, scan_char_recover, scan_line_comment, scan_number_recover,
    scan_raw_string_recover, scan_string_recover, unsigned_integer_value,
};

use crate::bigint::BigInt;
use crate::diagnostic::{render_diagnostic, render_diagnostic_with_index};
use crate::float::Float;
use crate::format::Comment;
use crate::span::{LineIndex, Span, Spanned};
use crate::spanned::{SpannedConstructor, SpannedField, SpannedValue, SpannedValueKind};
use crate::value::Value;

#[cfg(feature = "std")]
type FieldSet<'a> = HashSet<&'a str>;
#[cfg(not(feature = "std"))]
type FieldSet<'a> = BTreeSet<&'a str>;

/// Configurable resource bounds for parsing `.fln` documents.
///
/// Defaults match Flick's standard library (`Fln.default_limits`): nesting
/// depth `200`, `100_000` AST nodes, `10_000` items per collection, and
/// `16 MiB` of input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ParseLimits {
    /// Maximum nesting depth of containers, parenthesized expressions, and
    /// constructor arguments.
    pub max_depth: u32,
    /// Maximum total AST nodes constructed while parsing a document.
    pub max_nodes: usize,
    /// Maximum items in a single list, tuple, record, or constructor application.
    pub max_collection_len: usize,
    /// Maximum input length in UTF-8 bytes.
    pub max_input_size: usize,
}

impl ParseLimits {
    /// Default maximum nesting depth (`200`).
    pub const DEFAULT_MAX_DEPTH: u32 = 200;
    /// Default maximum AST node count (`100_000`).
    pub const DEFAULT_MAX_NODES: usize = 100_000;
    /// Default maximum items per collection (`10_000`).
    pub const DEFAULT_MAX_COLLECTION_LEN: usize = 10_000;
    /// Default maximum input size in bytes (`16 MiB`).
    pub const DEFAULT_MAX_INPUT_SIZE: usize = 16 * 1024 * 1024;

    /// Returns the default FLN parser resource bounds.
    pub const fn new() -> Self {
        Self {
            max_depth: Self::DEFAULT_MAX_DEPTH,
            max_nodes: Self::DEFAULT_MAX_NODES,
            max_collection_len: Self::DEFAULT_MAX_COLLECTION_LEN,
            max_input_size: Self::DEFAULT_MAX_INPUT_SIZE,
        }
    }

    /// Returns limits with no node, collection, or input-size cap while keeping
    /// the default nesting depth ceiling (`200`) to protect the call stack.
    pub const fn unlimited() -> Self {
        Self {
            max_depth: Self::DEFAULT_MAX_DEPTH,
            max_nodes: usize::MAX,
            max_collection_len: usize::MAX,
            max_input_size: usize::MAX,
        }
    }
}

impl Default for ParseLimits {
    fn default() -> Self {
        Self::new()
    }
}

/// Error returned when parsing an FLN document fails.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub struct ParseError {
    source_name: String,
    span: Span,
    line: usize,
    column: usize,
    message: String,
    expected: Vec<String>,
}

impl ParseError {
    /// Returns the source name supplied to [`parse_text`] or [`Parser::new`].
    pub fn source_name(&self) -> &str {
        &self.source_name
    }

    /// Returns the 0-based start byte offset where parsing failed.
    pub const fn offset(&self) -> usize {
        self.span.start
    }

    /// Returns the half-open UTF-8 byte [`Span`] of the offending token or region.
    pub const fn span(&self) -> Span {
        self.span
    }

    /// Returns the 1-based line number where parsing failed.
    pub const fn line(&self) -> usize {
        self.line
    }

    /// Returns the 1-based column number (in Unicode scalar values) where parsing failed.
    pub const fn column(&self) -> usize {
        self.column
    }

    /// Returns the primary error description.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Returns the list of expected tokens or constructs, if any.
    pub fn expected(&self) -> &[String] {
        &self.expected
    }

    /// Formats this parse error with a highlighted source line snippet and caret underline.
    pub fn render(&self, source: &str) -> String {
        render_diagnostic(
            &self.source_name,
            source,
            Some(self.span),
            &self.message,
            &self.expected,
        )
    }

    /// Formats this parse error with a highlighted source line snippet using a
    /// precomputed [`LineIndex`].
    pub fn render_with_index(&self, source: &str, index: &LineIndex) -> String {
        render_diagnostic_with_index(
            &self.source_name,
            source,
            index,
            Some(self.span),
            &self.message,
            &self.expected,
        )
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}:{}: {}",
            self.source_name, self.line, self.column, self.message
        )?;
        if !self.expected.is_empty() {
            write!(f, "; expected {}", self.expected.join(", "))?;
        }
        Ok(())
    }
}

impl Error for ParseError {}

/// Output of error-recovering parsing via [`parse_spanned_recover`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseOutput {
    /// Parsed (possibly partial) spanned AST, if a top-level value could be constructed.
    pub value: Option<SpannedValue>,
    /// All lexical and syntax errors collected during parsing.
    pub errors: Vec<ParseError>,
}

/// Parses a single-expression FLN document into a [`Value`].
///
/// `source_name` identifies the input in error messages (for example
/// `"config.fln"` or `"<stdin>"`).
///
/// # Examples
///
/// ```
/// use fln_ast::{Value, parse_text, render_text};
///
/// let ast = parse_text("config.fln", r#"Config { host = "localhost"; port = 8080 }"#)?;
/// assert_eq!(render_text(&ast), r#"Config { host = "localhost"; port = 8080 }"#);
/// # Ok::<(), fln_ast::ParseError>(())
/// ```
///
/// # Errors
///
/// Returns a [`ParseError`] with source name, byte span, and 1-based line
/// and column if `source` contains invalid FLN syntax, tabs outside strings
/// or comments, reserved Flick keywords used as record fields, duplicate
/// record fields, out-of-range integers, or trailing tokens.
pub fn parse_text(source_name: &str, source: &str) -> Result<Value, ParseError> {
    parse_text_with_limits(source_name, source, ParseLimits::default())
}

/// Parses a single-expression FLN document into a [`Value`] while enforcing
/// custom [`ParseLimits`].
///
/// # Errors
///
/// Returns a [`ParseError`] on syntax errors or when any bound in `limits` is
/// exceeded.
pub fn parse_text_with_limits(
    source_name: &str,
    source: &str,
    limits: ParseLimits,
) -> Result<Value, ParseError> {
    let mut parser = Parser::with_limits(source_name, source, limits);
    parser.parse_doc()
}

/// Parses a single-expression FLN document into a [`SpannedValue`], preserving
/// byte spans, numeric suffixes, and source record field order.
///
/// # Errors
///
/// Returns the first [`ParseError`] encountered.
pub fn parse_spanned(source_name: &str, source: &str) -> Result<SpannedValue, ParseError> {
    parse_spanned_with_limits(source_name, source, ParseLimits::default())
}

/// Parses a single-expression FLN document into a [`SpannedValue`] while
/// enforcing custom [`ParseLimits`].
///
/// # Errors
///
/// Returns the first [`ParseError`] encountered, including limit violations.
pub fn parse_spanned_with_limits(
    source_name: &str,
    source: &str,
    limits: ParseLimits,
) -> Result<SpannedValue, ParseError> {
    let mut parser = Parser::with_limits(source_name, source, limits);
    parser.parse_doc_spanned()
}

pub(crate) fn parse_spanned_with_comments(
    source_name: &str,
    source: &str,
    limits: ParseLimits,
) -> Result<(SpannedValue, Vec<Comment>), ParseError> {
    let mut parser = Parser::with_limits(source_name, source, limits);
    parser.check_input_size()?;
    let mut comments = Vec::new();
    let (toks, errors) = tokenize(source_name, source, Some(&mut comments), LexMode::FailFast);
    if let Some(first) = errors.into_iter().next() {
        return Err(first);
    }
    parser.toks = toks;
    parser.lexed = true;
    let spanned = parser.parse_doc_spanned()?;
    Ok((spanned, comments))
}

/// Parses comma-separated list elements without enclosing `[` `]` (used by `fln::qq::fln_list!`).
#[doc(hidden)]
pub fn parse_list_body(source_name: &str, source: &str) -> Result<Value, ParseError> {
    let mut parser = Parser::new(source_name, source);
    parser.ensure_lexed()?;
    let mut items = Vec::new();
    parser.ctx.push(Ctx::Bracket);
    while parser.raw().kind != TokKind::Eof {
        if items.len() >= parser.limits.max_collection_len {
            let span = parser.raw().span();
            return Err(parser.collection_limit_error(span, "list"));
        }
        parser.sep_taken = Some(parser.pos);
        let item = parser.parse_value_inner()?;
        items.push(item.into_value());
        if parser.raw().kind == TokKind::Comma {
            parser.pos += 1;
        } else {
            break;
        }
    }
    parser.ctx.pop();
    if parser.raw().kind != TokKind::Eof {
        let tok = parser.raw();
        return Err(parser.error_at_span(
            tok.span(),
            format!("unexpected token {:?}", parser.tok_text(tok)),
            vec![",".to_owned(), "end of input".to_owned()],
        ));
    }
    Ok(Value::List(items))
}

/// Parses comma-separated tuple elements without enclosing `(` `)` (used by `fln::qq::fln_tuple!`).
#[doc(hidden)]
pub fn parse_tuple_body(source_name: &str, source: &str) -> Result<Value, ParseError> {
    let mut parser = Parser::new(source_name, source);
    parser.ensure_lexed()?;
    let mut items = Vec::new();
    let mut had_comma = false;
    parser.ctx.push(Ctx::Bracket);
    while parser.raw().kind != TokKind::Eof {
        if items.len() >= parser.limits.max_collection_len {
            let span = parser.raw().span();
            return Err(parser.collection_limit_error(span, "tuple"));
        }
        parser.sep_taken = Some(parser.pos);
        let item = parser.parse_value_inner()?;
        items.push(item.into_value());
        if parser.raw().kind == TokKind::Comma {
            had_comma = true;
            parser.pos += 1;
        } else {
            break;
        }
    }
    parser.ctx.pop();
    if parser.raw().kind != TokKind::Eof {
        let tok = parser.raw();
        return Err(parser.error_at_span(
            tok.span(),
            format!("unexpected token {:?}", parser.tok_text(tok)),
            vec![",".to_owned(), "end of input".to_owned()],
        ));
    }
    if items.is_empty() || (items.len() == 1 && !had_comma) {
        return Err(parser.error_at_span(
            Span::new(0, source.len()),
            "tuples require a trailing comma for 1 element (`x,`) or at least 2 comma-separated elements",
            vec![",".to_owned()],
        ));
    }
    Ok(Value::Tuple(items))
}

/// Parses `;`-separated or layout-aligned record fields without enclosing `{` `}` (used by `fln::qq::fln_record!`).
#[doc(hidden)]
pub fn parse_record_body(source_name: &str, source: &str) -> Result<Value, ParseError> {
    let mut parser = Parser::new(source_name, source);
    parser.ensure_lexed()?;
    if parser.raw().kind == TokKind::Eof {
        return Ok(Value::Record(BTreeMap::new()));
    }
    let col = parser.raw().col;
    parser.ctx.push(Ctx::Aligned { col });
    let fields = parser.parse_record_contents();
    parser.ctx.pop();
    let fields = fields?;
    if parser.raw().kind != TokKind::Eof {
        let tok = parser.raw();
        return Err(parser.error_at_span(
            tok.span(),
            format!("unexpected token {:?}", parser.tok_text(tok)),
            vec!["end of input".to_owned()],
        ));
    }
    let mut map = BTreeMap::new();
    for field in fields {
        map.insert(field.name.into_inner(), field.value.into_value());
    }
    Ok(Value::Record(map))
}

/// Parses a single-expression FLN document with error recovery, collecting
/// multiple lexical and syntax errors and returning a partial [`SpannedValue`]
/// whenever possible.
pub fn parse_spanned_recover(source_name: &str, source: &str) -> ParseOutput {
    parse_spanned_recover_with_limits(source_name, source, ParseLimits::default())
}

/// Parses a single-expression FLN document with error recovery while enforcing
/// custom [`ParseLimits`].
pub fn parse_spanned_recover_with_limits(
    source_name: &str,
    source: &str,
    limits: ParseLimits,
) -> ParseOutput {
    let mut parser = Parser::with_limits(source_name, source, limits);
    parser.parse_doc_spanned_recover()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokKind {
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Semi,
    Eq,
    Dot,
    Minus,
    True,
    False,
    Ident,
    Con,
    RecordLabelKw,
    Keyword,
    Placeholder,
    Number(NumberKind),
    Char,
    String(StringStyle),
    Unknown,
    Eof,
}

impl TokKind {
    const fn is_closer(self) -> bool {
        matches!(self, Self::RParen | Self::RBracket | Self::RBrace)
    }
}

#[derive(Debug, Clone, Copy)]
struct Tok {
    kind: TokKind,
    start: usize,
    end: usize,
    col: u32,
    line_start: bool,
    line_indent: u32,
}

impl Tok {
    const fn span(self) -> Span {
        Span::new(self.start, self.end)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sep {
    Next,
    End,
}

#[derive(Debug, Clone, Copy)]
enum Ctx {
    Aligned { col: u32 },
    Inline { threshold: u32 },
    Bracket,
}

struct ParsedConPath {
    path: Vec<Spanned<String>>,
    name: Spanned<String>,
    span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LexMode {
    FailFast,
    Recover,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecoveryMode {
    FailFast,
    Recover,
}

/// Stateful FLN parser exposing both full-document and single-value entry points.
#[derive(Debug, Clone)]
pub struct Parser<'src> {
    source_name: String,
    input: &'src str,
    toks: Vec<Tok>,
    lexed: bool,
    pos: usize,
    ctx: Vec<Ctx>,
    sep_taken: Option<usize>,
    depth: u32,
    nodes: usize,
    limits: ParseLimits,
    recovery: RecoveryMode,
    errors: Vec<ParseError>,
    line_index: Option<LineIndex>,
}

impl<'src> Parser<'src> {
    /// Creates a new parser positioned at the beginning of `input` with
    /// [`ParseLimits::default`].
    pub fn new(source_name: impl Into<String>, input: &'src str) -> Self {
        Self::with_limits(source_name, input, ParseLimits::default())
    }

    /// Creates a new parser positioned at the beginning of `input` enforcing
    /// custom [`ParseLimits`].
    pub fn with_limits(
        source_name: impl Into<String>,
        input: &'src str,
        limits: ParseLimits,
    ) -> Self {
        Self {
            source_name: source_name.into(),
            input,
            toks: Vec::new(),
            lexed: false,
            pos: 0,
            ctx: Vec::with_capacity(16),
            sep_taken: None,
            depth: 0,
            nodes: 0,
            limits,
            recovery: RecoveryMode::FailFast,
            errors: Vec::new(),
            line_index: None,
        }
    }

    /// Returns the active [`ParseLimits`] configured on this parser.
    pub const fn limits(&self) -> ParseLimits {
        self.limits
    }

    /// Returns the current byte offset within the input.
    pub fn position(&self) -> usize {
        if !self.lexed {
            return 0;
        }
        self.toks.get(self.pos).map_or(0, |tok| tok.start)
    }

    /// Returns the unparsed suffix of the input.
    pub fn remaining(&self) -> &'src str {
        let pos = self.position().min(self.input.len());
        &self.input[pos..]
    }

    /// Parses a single top-level [`Value`] and rejects any trailing tokens.
    pub fn parse_doc(&mut self) -> Result<Value, ParseError> {
        self.parse_doc_spanned().map(SpannedValue::into_value)
    }

    /// Parses a single top-level [`SpannedValue`] and rejects any trailing tokens.
    pub fn parse_doc_spanned(&mut self) -> Result<SpannedValue, ParseError> {
        self.recovery = RecoveryMode::FailFast;
        self.ensure_lexed()?;
        let root_col = self.raw().col;
        self.ctx.push(Ctx::Aligned { col: root_col });
        self.sep_taken = Some(self.pos);
        let value = self.parse_value_spanned();
        self.ctx.pop();
        let value = value?;
        if self.raw().kind != TokKind::Eof {
            let tok = self.raw();
            return Err(self.error_at_span(
                tok.span(),
                format!("unexpected token {:?}", self.tok_text(tok)),
                vec!["end of input".to_owned()],
            ));
        }
        Ok(value)
    }

    /// Parses a single top-level [`SpannedValue`] with error recovery,
    /// returning a partial AST together with every lexical and syntax error.
    pub fn parse_doc_spanned_recover(&mut self) -> ParseOutput {
        self.recovery = RecoveryMode::Recover;
        self.errors.clear();
        self.ctx.clear();
        self.sep_taken = None;
        self.depth = 0;
        self.nodes = 0;
        if let Err(err) = self.check_input_size() {
            return ParseOutput {
                value: None,
                errors: vec![err],
            };
        }
        let (toks, lex_errors) = tokenize(&self.source_name, self.input, None, LexMode::Recover);
        self.toks = toks;
        self.lexed = true;
        self.pos = 0;
        self.errors.extend(lex_errors);

        let root_col = self.raw().col;
        self.ctx.push(Ctx::Aligned { col: root_col });
        self.sep_taken = Some(self.pos);
        let value = match self.parse_value_spanned() {
            Ok(v) => Some(v),
            Err(err) => {
                self.errors.push(err);
                None
            }
        };
        self.ctx.pop();

        if value.is_some() && self.raw().kind != TokKind::Eof {
            let tok = self.raw();
            let err = self.error_at_span(
                tok.span(),
                format!("unexpected token {:?}", self.tok_text(tok)),
                vec!["end of input".to_owned()],
            );
            self.errors.push(err);
        }

        ParseOutput {
            value,
            errors: mem::take(&mut self.errors),
        }
    }

    /// Parses a single FLN [`Value`] from the current token position.
    pub fn parse_value(&mut self) -> Result<Value, ParseError> {
        self.parse_value_spanned().map(SpannedValue::into_value)
    }

    /// Parses a single FLN [`SpannedValue`] from the current token position.
    pub fn parse_value_spanned(&mut self) -> Result<SpannedValue, ParseError> {
        self.ensure_lexed()?;
        if self.ctx.is_empty() {
            let root_col = self.raw().col;
            self.ctx.push(Ctx::Aligned { col: root_col });
            self.sep_taken = Some(self.pos);
            let res = self.parse_value_inner();
            self.ctx.pop();
            return res;
        }
        self.parse_value_inner()
    }

    fn parse_value_inner(&mut self) -> Result<SpannedValue, ParseError> {
        if self.sep().is_some() {
            let tok = self.raw();
            return Err(self.error_at_span(
                tok.span(),
                "unexpected end of expression",
                vec!["FLN value".to_owned()],
            ));
        }
        if self.raw().kind == TokKind::Minus {
            return self.parse_negative_number();
        }
        self.parse_app()
    }

    fn parse_negative_number(&mut self) -> Result<SpannedValue, ParseError> {
        let minus = self.raw();
        self.pos += 1;
        if self.sep().is_some() {
            return Err(self.error_at_span(
                self.raw().span(),
                "expected numeric literal after `-`",
                vec!["number".to_owned()],
            ));
        }
        let tok = self.raw();
        match tok.kind {
            TokKind::Number(kind) => {
                self.pos += 1;
                let span = Span::new(minus.start, tok.end);
                self.bump_node(span)?;
                self.decode_number(tok, kind, true, span)
            }
            _ => Err(self.error_at_span(
                tok.span(),
                format!(
                    "expected numeric literal after `-`, found {:?}",
                    self.tok_text(tok)
                ),
                vec!["number".to_owned()],
            )),
        }
    }

    fn parse_app(&mut self) -> Result<SpannedValue, ParseError> {
        if self.raw().kind == TokKind::Con {
            let head = self.parse_con_path()?;
            self.bump_node(head.span)?;
            let mut end = head.span.end;
            let mut args = Vec::new();
            if self.sep().is_none() && self.at_arg_start() {
                self.enter(head.span)?;
                let res = self.parse_con_args(&mut args, &mut end);
                self.depth -= 1;
                res?;
            }
            return Ok(SpannedValue::new(
                SpannedValueKind::Constructor(SpannedConstructor {
                    path: head.path,
                    name: head.name,
                    args,
                }),
                Span::new(head.span.start, end),
            ));
        }
        self.parse_atom()
    }

    fn parse_con_args(
        &mut self,
        args: &mut Vec<SpannedValue>,
        end: &mut usize,
    ) -> Result<(), ParseError> {
        while self.sep().is_none() && self.at_arg_start() {
            if args.len() >= self.limits.max_collection_len {
                return Err(self.collection_limit_error(self.raw().span(), "constructor argument"));
            }
            let arg = self.parse_atom()?;
            *end = arg.span.end;
            args.push(arg);
        }
        Ok(())
    }

    fn parse_con_path(&mut self) -> Result<ParsedConPath, ParseError> {
        let first = self.raw();
        self.pos += 1;
        let mut end = first.end;
        let mut segments = vec![Spanned::new(self.tok_text(first).to_owned(), first.span())];
        while self.raw().kind == TokKind::Dot && self.adjacent() {
            let dot = self.raw();
            let next = self.peek(1);
            if next.start != dot.end {
                return Err(self.error_at_span(
                    dot.span(),
                    "unexpected `.` after constructor",
                    vec!["constructor segment without spaces".to_owned()],
                ));
            }
            if next.kind != TokKind::Con {
                return Err(self.error_at_span(
                    next.span(),
                    format!(
                        "expected uppercase constructor name after `.`, found {:?}",
                        self.tok_text(next)
                    ),
                    vec!["constructor name".to_owned()],
                ));
            }
            self.pos += 2;
            end = next.end;
            segments.push(Spanned::new(self.tok_text(next).to_owned(), next.span()));
        }
        let name = segments
            .pop()
            .expect("constructor path has at least one segment");
        Ok(ParsedConPath {
            path: segments,
            name,
            span: Span::new(first.start, end),
        })
    }

    fn parse_atom(&mut self) -> Result<SpannedValue, ParseError> {
        self.parse_atom_inner()
    }

    fn parse_atom_inner(&mut self) -> Result<SpannedValue, ParseError> {
        let tok = self.raw();
        match tok.kind {
            TokKind::True => {
                self.bump_node(tok.span())?;
                self.pos += 1;
                Ok(SpannedValue::new(SpannedValueKind::Bool(true), tok.span()))
            }
            TokKind::False => {
                self.bump_node(tok.span())?;
                self.pos += 1;
                Ok(SpannedValue::new(SpannedValueKind::Bool(false), tok.span()))
            }
            TokKind::Number(kind) => {
                self.bump_node(tok.span())?;
                self.pos += 1;
                self.decode_number(tok, kind, false, tok.span())
            }
            TokKind::Char => {
                self.bump_node(tok.span())?;
                self.pos += 1;
                let raw_tok = self.tok_text(tok);
                let Some(ch) = decode_char(raw_tok) else {
                    return Err(self.error_at_span(
                        tok.span(),
                        format!("invalid character literal {raw_tok:?}"),
                        vec!["character literal".to_owned()],
                    ));
                };
                let canonical = format!("'{}'", escape_char(ch));
                let raw = (raw_tok != canonical).then(|| raw_tok.to_owned());
                Ok(SpannedValue::new(
                    SpannedValueKind::Char { value: ch, raw },
                    tok.span(),
                ))
            }
            TokKind::String(style) => {
                self.bump_node(tok.span())?;
                self.pos += 1;
                let raw_tok = self.tok_text(tok);
                let raw = match style {
                    StringStyle::Standard => None,
                    StringStyle::Raw { .. } => {
                        let normalized =
                            if raw_tok.as_bytes().contains(&b'\r') && !raw_tok.contains("\r\r\n") {
                                raw_tok.replace("\r\n", "\n")
                            } else {
                                raw_tok.to_owned()
                            };
                        Some(normalized)
                    }
                    StringStyle::Multiline => Some(raw_tok.to_owned()),
                };
                Ok(SpannedValue::new(
                    SpannedValueKind::String {
                        value: decode_string(raw_tok),
                        style,
                        raw,
                    },
                    tok.span(),
                ))
            }
            TokKind::Con => {
                let head = self.parse_con_path()?;
                self.bump_node(head.span)?;
                Ok(SpannedValue::new(
                    SpannedValueKind::Constructor(SpannedConstructor {
                        path: head.path,
                        name: head.name,
                        args: Vec::new(),
                    }),
                    head.span,
                ))
            }
            TokKind::LParen => self.parse_paren(),
            TokKind::LBracket => self.parse_list(),
            TokKind::LBrace => self.parse_record(),
            TokKind::Eof => Err(self.error_at_span(
                tok.span(),
                "unexpected end of input",
                vec!["FLN value".to_owned()],
            )),
            _ => Err(self.error_at_span(
                tok.span(),
                format!("unexpected token {:?}", self.tok_text(tok)),
                vec!["FLN value".to_owned()],
            )),
        }
    }

    fn parse_paren(&mut self) -> Result<SpannedValue, ParseError> {
        let opener = self.raw();
        self.pos += 1;
        if self.raw().kind == TokKind::RParen {
            let close = self.raw();
            let span = Span::new(opener.start, close.end);
            self.bump_node(span)?;
            self.pos += 1;
            return Ok(SpannedValue::new(SpannedValueKind::Unit, span));
        }
        self.enter(opener.span())?;
        self.ctx.push(Ctx::Bracket);
        let result = self.parse_paren_contents(opener);
        self.ctx.pop();
        self.depth -= 1;
        result
    }

    fn parse_paren_contents(&mut self, opener: Tok) -> Result<SpannedValue, ParseError> {
        let mut first = self.parse_value_spanned()?;
        if self.raw().kind == TokKind::Comma {
            self.bump_node(opener.span())?;
            if self.limits.max_collection_len == 0 {
                let err = self.collection_limit_error(first.span, "tuple");
                if self.recovery == RecoveryMode::Recover {
                    self.errors.push(err);
                    self.skip_to_closer(TokKind::RParen);
                    let end = self.expect_closer(TokKind::RParen, ")")?;
                    first.span = Span::new(opener.start, end);
                    return Ok(first);
                }
                return Err(err);
            }
            self.pos += 1;
            let mut items = vec![first];
            if self.raw().kind != TokKind::RParen {
                loop {
                    if items.len() >= self.limits.max_collection_len {
                        let err = self.collection_limit_error(self.raw().span(), "tuple");
                        if self.recovery == RecoveryMode::Recover {
                            self.errors.push(err);
                            self.skip_to_closer(TokKind::RParen);
                            break;
                        }
                        return Err(err);
                    }
                    match self.parse_value_spanned() {
                        Ok(item) => items.push(item),
                        Err(err) if self.recovery == RecoveryMode::Recover => {
                            self.errors.push(err);
                            if self.nodes >= self.limits.max_nodes {
                                self.skip_to_closer(TokKind::RParen);
                                break;
                            }
                            self.skip_to_delim(TokKind::Comma, TokKind::RParen);
                            if self.raw().kind == TokKind::RParen || self.raw().kind == TokKind::Eof
                            {
                                break;
                            }
                        }
                        Err(err) => return Err(err),
                    }
                    if self.raw().kind == TokKind::Comma {
                        self.pos += 1;
                        if self.raw().kind == TokKind::RParen {
                            break;
                        }
                    } else if self.recovery == RecoveryMode::Recover
                        && self.raw().kind != TokKind::RParen
                    {
                        let tok = self.raw();
                        let err = self.error_at_span(
                            tok.span(),
                            format!("expected `,` or `)`, found {:?}", self.tok_text(tok)),
                            vec![",".to_owned(), ")".to_owned()],
                        );
                        self.errors.push(err);
                        self.skip_to_delim(TokKind::Comma, TokKind::RParen);
                        if self.raw().kind == TokKind::Comma {
                            self.pos += 1;
                            if self.raw().kind == TokKind::RParen {
                                break;
                            }
                        } else {
                            break;
                        }
                    } else {
                        break;
                    }
                }
            }
            let end = self.expect_closer(TokKind::RParen, ")")?;
            Ok(SpannedValue::new(
                SpannedValueKind::Tuple(items),
                Span::new(opener.start, end),
            ))
        } else {
            let end = self.expect_closer(TokKind::RParen, ")")?;
            first.span = Span::new(opener.start, end);
            Ok(first)
        }
    }

    fn parse_list(&mut self) -> Result<SpannedValue, ParseError> {
        let opener = self.raw();
        self.bump_node(opener.span())?;
        self.pos += 1;
        if self.raw().kind == TokKind::RBracket {
            let close = self.raw();
            self.pos += 1;
            return Ok(SpannedValue::new(
                SpannedValueKind::List(Vec::new()),
                Span::new(opener.start, close.end),
            ));
        }
        self.enter(opener.span())?;
        self.ctx.push(Ctx::Bracket);
        let result = self.parse_list_contents(opener);
        self.ctx.pop();
        self.depth -= 1;
        result
    }

    fn parse_list_contents(&mut self, opener: Tok) -> Result<SpannedValue, ParseError> {
        let mut items = Vec::new();
        while self.raw().kind != TokKind::RBracket {
            if self.raw().kind == TokKind::Eof {
                let err = self.error_at_span(
                    self.raw().span(),
                    "unexpected end of input in list",
                    vec!["]".to_owned()],
                );
                if self.recovery == RecoveryMode::Recover {
                    self.errors.push(err);
                    return Ok(SpannedValue::new(
                        SpannedValueKind::List(items),
                        Span::new(opener.start, self.raw().end),
                    ));
                }
                return Err(err);
            }
            if items.len() >= self.limits.max_collection_len {
                let err = self.collection_limit_error(self.raw().span(), "list");
                if self.recovery == RecoveryMode::Recover {
                    self.errors.push(err);
                    self.skip_to_closer(TokKind::RBracket);
                    break;
                }
                return Err(err);
            }
            match self.parse_value_spanned() {
                Ok(item) => items.push(item),
                Err(err) if self.recovery == RecoveryMode::Recover => {
                    self.errors.push(err);
                    if self.nodes >= self.limits.max_nodes {
                        self.skip_to_closer(TokKind::RBracket);
                        break;
                    }
                    self.skip_to_delim(TokKind::Comma, TokKind::RBracket);
                    if self.raw().kind == TokKind::RBracket || self.raw().kind == TokKind::Eof {
                        break;
                    }
                }
                Err(err) => return Err(err),
            }
            if self.raw().kind == TokKind::Comma {
                self.pos += 1;
            } else if self.recovery == RecoveryMode::Recover && self.raw().kind != TokKind::RBracket
            {
                let tok = self.raw();
                let err = self.error_at_span(
                    tok.span(),
                    format!("expected `,` or `]`, found {:?}", self.tok_text(tok)),
                    vec![",".to_owned(), "]".to_owned()],
                );
                self.errors.push(err);
                self.skip_to_delim(TokKind::Comma, TokKind::RBracket);
                if self.raw().kind == TokKind::Comma {
                    self.pos += 1;
                } else {
                    break;
                }
            } else {
                break;
            }
        }
        let end = self.expect_closer(TokKind::RBracket, "]")?;
        Ok(SpannedValue::new(
            SpannedValueKind::List(items),
            Span::new(opener.start, end),
        ))
    }

    fn parse_record(&mut self) -> Result<SpannedValue, ParseError> {
        let opener = self.raw();
        self.bump_node(opener.span())?;
        self.pos += 1;
        if self.raw().kind == TokKind::RBrace {
            let close = self.raw();
            self.pos += 1;
            return Ok(SpannedValue::new(
                SpannedValueKind::Record(Vec::new()),
                Span::new(opener.start, close.end),
            ));
        }
        self.enter(opener.span())?;
        let col = self.raw().col;
        self.ctx.push(Ctx::Aligned { col });
        let result = self.parse_record_contents();
        self.ctx.pop();
        self.depth -= 1;
        let fields = result?;
        let end = self.expect_closer(TokKind::RBrace, "}")?;
        Ok(SpannedValue::new(
            SpannedValueKind::Record(fields),
            Span::new(opener.start, end),
        ))
    }

    fn parse_record_contents(&mut self) -> Result<Vec<SpannedField>, ParseError> {
        let mut fields: Vec<SpannedField> = Vec::new();
        let mut seen: Option<FieldSet<'src>> = None;
        let mut first = true;
        loop {
            if self.raw().kind == TokKind::RBrace {
                break;
            }
            if first {
                self.sep_taken = Some(self.pos);
            } else if self.raw().kind == TokKind::Semi {
                self.pos += 1;
                if self.raw().kind == TokKind::RBrace || self.sep() == Some(Sep::End) {
                    break;
                }
                self.sep_taken = Some(self.pos);
            } else {
                match self.sep() {
                    Some(Sep::Next) => {
                        self.sep_taken = Some(self.pos);
                    }
                    Some(Sep::End) => break,
                    None => {
                        let tok = self.raw();
                        let err = self.error_at_span(
                            tok.span(),
                            format!(
                                "expected `;` or new line between record fields, found {:?}",
                                self.tok_text(tok)
                            ),
                            vec![";".to_owned(), "}".to_owned()],
                        );
                        if self.recovery == RecoveryMode::Recover {
                            self.errors.push(err);
                            self.skip_record_entry();
                            continue;
                        }
                        return Err(err);
                    }
                }
            }
            first = false;
            if self.raw().kind == TokKind::RBrace || self.raw().kind == TokKind::Eof {
                break;
            }
            if fields.len() >= self.limits.max_collection_len {
                let err = self.collection_limit_error(self.raw().span(), "record");
                if self.recovery == RecoveryMode::Recover {
                    self.errors.push(err);
                    self.skip_to_closer(TokKind::RBrace);
                    break;
                }
                return Err(err);
            }
            match self.parse_record_field() {
                Ok(field) => {
                    if let Err(err) = self.push_unique_field(&mut fields, &mut seen, field) {
                        if self.recovery == RecoveryMode::Recover {
                            self.errors.push(err);
                        } else {
                            return Err(err);
                        }
                    }
                }
                Err(err) if self.recovery == RecoveryMode::Recover => {
                    self.errors.push(err);
                    if self.nodes >= self.limits.max_nodes {
                        self.skip_to_closer(TokKind::RBrace);
                        break;
                    }
                    self.skip_record_entry();
                }
                Err(err) => return Err(err),
            }
        }
        Ok(fields)
    }

    fn push_unique_field(
        &mut self,
        fields: &mut Vec<SpannedField>,
        seen: &mut Option<FieldSet<'src>>,
        field: SpannedField,
    ) -> Result<(), ParseError> {
        /// Records with at most this many fields check duplicates linearly to
        /// avoid allocating a set per record.
        const LINEAR_DUPLICATE_LIMIT: usize = 12;

        let name_span = field.name.span();
        let name_slice = &self.input[name_span.start..name_span.end];
        let is_unique = if let Some(set) = seen {
            set.insert(name_slice)
        } else if fields.iter().any(|f| f.name.get_ref() == name_slice) {
            false
        } else {
            if fields.len() >= LINEAR_DUPLICATE_LIMIT {
                #[cfg(feature = "std")]
                let mut set = HashSet::with_capacity(fields.len() * 2);
                #[cfg(not(feature = "std"))]
                let mut set = BTreeSet::new();
                for existing in fields.iter() {
                    let sp = existing.name.span();
                    set.insert(&self.input[sp.start..sp.end]);
                }
                set.insert(name_slice);
                *seen = Some(set);
            }
            true
        };
        if is_unique {
            fields.push(field);
            Ok(())
        } else {
            Err(self.error_at_span(
                field.name.span(),
                format!("duplicate record field `{}`", field.name.get_ref()),
                vec!["unique field name".to_owned()],
            ))
        }
    }

    fn parse_record_field(&mut self) -> Result<SpannedField, ParseError> {
        let name_tok = self.raw();
        let name = match name_tok.kind {
            TokKind::Ident | TokKind::Con | TokKind::RecordLabelKw => {
                self.pos += 1;
                Spanned::new(self.tok_text(name_tok).to_owned(), name_tok.span())
            }
            TokKind::Keyword => {
                return Err(self.error_at_span(
                    name_tok.span(),
                    format!(
                        "reserved Flick keyword `{}` cannot be used as a record field name",
                        self.tok_text(name_tok)
                    ),
                    vec!["record field name".to_owned()],
                ));
            }
            TokKind::Placeholder => {
                return Err(self.error_at_span(
                    name_tok.span(),
                    format!(
                        "numbered placeholder `{}` cannot be used as a record field name",
                        self.tok_text(name_tok)
                    ),
                    vec!["record field name".to_owned()],
                ));
            }
            _ => {
                return Err(self.error_at_span(
                    name_tok.span(),
                    format!(
                        "expected record field name, found {:?}",
                        self.tok_text(name_tok)
                    ),
                    vec!["record field name".to_owned()],
                ));
            }
        };

        self.expect(TokKind::Eq, "=")?;

        if self.sep().is_some() {
            return Err(self.error_at_span(
                self.raw().span(),
                "expected an indented value on the next line",
                vec!["FLN value".to_owned()],
            ));
        }

        let value_tok = self.raw();
        let value_ctx = if value_tok.line_start {
            Ctx::Aligned { col: value_tok.col }
        } else {
            let threshold = value_tok.line_indent.max(self.aligned_col());
            Ctx::Inline { threshold }
        };
        self.ctx.push(value_ctx);
        self.sep_taken = Some(self.pos);
        let value = self.parse_value_spanned();
        self.ctx.pop();
        let value = value?;
        let span = Span::new(name.span().start, value.span.end);
        Ok(SpannedField { name, value, span })
    }

    fn skip_to_closer(&mut self, close: TokKind) {
        let mut depth = 0_usize;
        while self.raw().kind != TokKind::Eof {
            let kind = self.raw().kind;
            if depth == 0 && kind == close {
                break;
            }
            match kind {
                TokKind::LParen | TokKind::LBracket | TokKind::LBrace => depth += 1,
                TokKind::RParen | TokKind::RBracket | TokKind::RBrace => {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                }
                _ => {}
            }
            self.pos += 1;
        }
    }

    fn skip_to_delim(&mut self, sep: TokKind, close: TokKind) {
        let mut depth = 0_usize;
        let start_pos = self.pos;
        while self.raw().kind != TokKind::Eof {
            let kind = self.raw().kind;
            if depth == 0 && (kind == sep || kind == close) {
                break;
            }
            match kind {
                TokKind::LParen | TokKind::LBracket | TokKind::LBrace => depth += 1,
                TokKind::RParen | TokKind::RBracket | TokKind::RBrace => {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                }
                _ => {}
            }
            self.pos += 1;
        }
        if self.pos == start_pos && self.raw().kind != TokKind::Eof && self.raw().kind != close {
            self.pos += 1;
        }
    }

    fn skip_record_entry(&mut self) {
        let mut depth = 0_usize;
        let start_pos = self.pos;
        while self.raw().kind != TokKind::Eof {
            if depth == 0
                && (self.raw().kind == TokKind::Semi
                    || self.raw().kind == TokKind::RBrace
                    || (self.pos > start_pos && self.sep().is_some()))
            {
                break;
            }
            match self.raw().kind {
                TokKind::LParen | TokKind::LBracket | TokKind::LBrace => depth += 1,
                TokKind::RParen | TokKind::RBracket | TokKind::RBrace => {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                }
                _ => {}
            }
            self.pos += 1;
        }
        if self.pos == start_pos
            && self.raw().kind != TokKind::Eof
            && self.raw().kind != TokKind::RBrace
            && self.raw().kind != TokKind::Semi
        {
            self.pos += 1;
        }
    }

    fn decode_number(
        &mut self,
        tok: Tok,
        kind: NumberKind,
        negative: bool,
        span: Span,
    ) -> Result<SpannedValue, ParseError> {
        let text = self.tok_text(tok);
        let value_kind = match kind {
            NumberKind::Integer { radix, suffix } => {
                let value = self.decode_integer(text, suffix, negative, span)?;
                let raw = if radix != Radix::Decimal
                    || text.as_bytes().contains(&b'_')
                    || (negative && value == 0)
                {
                    Some(format_signed_raw(text, negative))
                } else {
                    None
                };
                SpannedValueKind::Int { value, suffix, raw }
            }
            NumberKind::Float { suffix } => {
                let value = self.decode_float(text, suffix, negative, span)?;
                let raw = non_canonical_float_raw(text, negative, value, suffix);
                SpannedValueKind::Float { value, suffix, raw }
            }
            NumberKind::BigInt { radix } => {
                let cleaned = bigint_digits(text);
                let Some(decimal) = bigint_to_decimal(&cleaned) else {
                    return Err(self.error_at_span(
                        span,
                        format!("invalid BigInt literal {text:?}"),
                        vec!["BigInt literal".to_owned()],
                    ));
                };
                let value = BigInt::from_sign_and_decimal(negative, decimal);
                let raw = if radix != Radix::Decimal
                    || text.as_bytes().contains(&b'_')
                    || (negative && value.is_zero())
                {
                    Some(format_signed_raw(text, negative))
                } else {
                    None
                };
                SpannedValueKind::BigInt { value, raw }
            }
        };
        Ok(SpannedValue::new(value_kind, span))
    }

    fn decode_integer(
        &mut self,
        text: &str,
        suffix: Option<NumSuffix>,
        negative: bool,
        span: Span,
    ) -> Result<i128, ParseError> {
        if negative && suffix.is_some_and(NumSuffix::is_unsigned) {
            return Err(self.error_at_span(
                span,
                format!("cannot negate unsigned integer literal {text}"),
                vec!["non-negative unsigned integer".to_owned()],
            ));
        }
        let Some(mag) = unsigned_integer_value(text) else {
            return Err(self.error_at_span(
                span,
                format!("integer literal out of 128-bit range: {text}"),
                vec!["integer literal".to_owned()],
            ));
        };
        let signed = if negative {
            if mag == i128::MIN.unsigned_abs() {
                i128::MIN
            } else if let Ok(pos) = i128::try_from(mag) {
                -pos
            } else {
                return Err(self.error_at_span(
                    span,
                    format!("integer literal out of 128-bit signed range: -{text}"),
                    vec!["signed 128-bit integer".to_owned()],
                ));
            }
        } else if let Ok(pos) = i128::try_from(mag) {
            pos
        } else {
            return Err(self.error_at_span(
                span,
                format!("integer literal out of 128-bit signed range: {text}"),
                vec!["signed 128-bit integer".to_owned()],
            ));
        };

        if let Some(suf) = suffix
            && !fits_int_suffix(signed, suf)
        {
            return Err(self.error_at_span(
                span,
                format!(
                    "integer literal {signed} out of range for `{}`",
                    suf.as_str()
                ),
                vec![suf.as_str().to_owned()],
            ));
        }

        Ok(signed)
    }

    fn decode_float(
        &mut self,
        text: &str,
        suffix: Option<NumSuffix>,
        negative: bool,
        span: Span,
    ) -> Result<Float, ParseError> {
        let raw = match suffix {
            Some(NumSuffix::Float32) => float32_value(text).map(f64::from),
            _ => number_value(text),
        };
        let Some(num) = raw else {
            return Err(self.error_at_span(
                span,
                format!("invalid floating-point literal {text:?}"),
                vec!["floating-point number".to_owned()],
            ));
        };
        if !num.is_finite() {
            return Err(self.error_at_span(
                span,
                format!("floating-point literal out of finite range: {text}"),
                vec!["finite floating-point number".to_owned()],
            ));
        }
        let value = if negative { -num } else { num };
        Ok(Float::new(value))
    }

    fn expect(&mut self, kind: TokKind, label: &str) -> Result<Tok, ParseError> {
        let tok = self.raw();
        if tok.kind == kind {
            self.pos += 1;
            Ok(tok)
        } else if tok.kind == TokKind::Eof {
            Err(self.error_at_span(
                tok.span(),
                format!("unexpected end of input, expected `{label}`"),
                vec![label.to_owned()],
            ))
        } else {
            Err(self.error_at_span(
                tok.span(),
                format!("expected `{label}`, found {:?}", self.tok_text(tok)),
                vec![label.to_owned()],
            ))
        }
    }

    fn expect_closer(&mut self, kind: TokKind, label: &str) -> Result<usize, ParseError> {
        match self.expect(kind, label) {
            Ok(tok) => Ok(tok.end),
            Err(err) if self.recovery == RecoveryMode::Recover => {
                self.errors.push(err);
                Ok(self.raw().start)
            }
            Err(err) => Err(err),
        }
    }

    fn check_input_size(&mut self) -> Result<(), ParseError> {
        if self.input.len() > self.limits.max_input_size {
            return Err(self.error_at_span(
                Span::new(0, 0),
                format!(
                    "input size ({} bytes) exceeds limit of {} bytes",
                    self.input.len(),
                    self.limits.max_input_size
                ),
                Vec::new(),
            ));
        }
        Ok(())
    }

    fn enter(&mut self, span: Span) -> Result<(), ParseError> {
        if self.depth >= self.limits.max_depth {
            return Err(self.error_at_span(
                span,
                format!(
                    "maximum nesting depth exceeded (limit: {})",
                    self.limits.max_depth
                ),
                Vec::new(),
            ));
        }
        self.depth += 1;
        Ok(())
    }

    #[inline]
    fn bump_node(&mut self, span: Span) -> Result<(), ParseError> {
        if self.nodes >= self.limits.max_nodes {
            return Err(self.error_at_span(
                span,
                format!("AST node count exceeds limit of {}", self.limits.max_nodes),
                Vec::new(),
            ));
        }
        self.nodes += 1;
        Ok(())
    }

    fn collection_limit_error(&mut self, span: Span, kind: &str) -> ParseError {
        self.error_at_span(
            span,
            format!(
                "{kind} length exceeds limit of {}",
                self.limits.max_collection_len
            ),
            Vec::new(),
        )
    }

    #[inline]
    fn ensure_lexed(&mut self) -> Result<(), ParseError> {
        if !self.lexed {
            self.check_input_size()?;
            let (toks, errors) = tokenize(&self.source_name, self.input, None, LexMode::FailFast);
            if let Some(first) = errors.into_iter().next() {
                return Err(first);
            }
            self.toks = toks;
            self.lexed = true;
        }
        Ok(())
    }

    #[inline]
    fn raw(&self) -> Tok {
        debug_assert!(self.lexed, "lexer initialized before reading");
        self.toks[self.pos.min(self.toks.len() - 1)]
    }

    #[inline]
    fn peek(&self, offset: usize) -> Tok {
        debug_assert!(self.lexed, "lexer initialized before reading");
        self.toks[(self.pos + offset).min(self.toks.len() - 1)]
    }

    #[inline]
    fn adjacent(&self) -> bool {
        if self.pos == 0 {
            return false;
        }
        debug_assert!(self.lexed, "lexer initialized before reading");
        let prev = self.toks[self.pos - 1];
        self.raw().start == prev.end
    }

    #[inline]
    fn tok_text(&self, tok: Tok) -> &'src str {
        &self.input[tok.start..tok.end]
    }

    fn at_arg_start(&self) -> bool {
        matches!(
            self.raw().kind,
            TokKind::LParen
                | TokKind::LBracket
                | TokKind::LBrace
                | TokKind::True
                | TokKind::False
                | TokKind::Number(_)
                | TokKind::Char
                | TokKind::String(_)
                | TokKind::Con
        )
    }

    fn aligned_col(&self) -> u32 {
        self.ctx
            .iter()
            .rev()
            .find_map(|ctx| match *ctx {
                Ctx::Aligned { col } => Some(col),
                Ctx::Inline { .. } | Ctx::Bracket => None,
            })
            .unwrap_or(0)
    }

    fn sep(&self) -> Option<Sep> {
        let tok = self.raw();
        if tok.kind == TokKind::Eof {
            return Some(Sep::End);
        }
        if self.sep_taken == Some(self.pos) {
            return None;
        }
        let &ctx = self.ctx.last()?;
        match ctx {
            Ctx::Bracket => {
                if tok.kind.is_closer() {
                    None
                } else if tok.line_start && (tok.col == 0 || tok.col < self.aligned_col()) {
                    Some(Sep::End)
                } else {
                    None
                }
            }
            Ctx::Aligned { col } => {
                if !tok.line_start || tok.col > col {
                    None
                } else if tok.col == col {
                    Some(Sep::Next)
                } else {
                    Some(Sep::End)
                }
            }
            Ctx::Inline { threshold } => {
                if tok.line_start && tok.col <= threshold {
                    Some(Sep::End)
                } else {
                    None
                }
            }
        }
    }

    fn error_at_span(
        &mut self,
        span: Span,
        message: impl Into<String>,
        expected: Vec<String>,
    ) -> ParseError {
        let index = self
            .line_index
            .get_or_insert_with(|| LineIndex::new(self.input));
        let lc = index.line_col(self.input, span.start);
        make_error_at(
            &self.source_name,
            span,
            lc.line,
            lc.column,
            message,
            expected,
        )
    }
}

pub(crate) fn fits_int_suffix(value: i128, suffix: NumSuffix) -> bool {
    match suffix {
        NumSuffix::Int8 => i8::try_from(value).is_ok(),
        NumSuffix::Int16 => i16::try_from(value).is_ok(),
        NumSuffix::Int32 => i32::try_from(value).is_ok(),
        NumSuffix::Int64 => i64::try_from(value).is_ok(),
        NumSuffix::UInt8 => u8::try_from(value).is_ok(),
        NumSuffix::UInt16 => u16::try_from(value).is_ok(),
        NumSuffix::UInt32 => u32::try_from(value).is_ok(),
        NumSuffix::UInt64 => u64::try_from(value).is_ok(),
        NumSuffix::Float32 => false,
    }
}

fn format_signed_raw(text: &str, negative: bool) -> String {
    if negative {
        let mut out = String::with_capacity(1 + text.len());
        out.push('-');
        out.push_str(text);
        out
    } else {
        text.to_owned()
    }
}

fn non_canonical_float_raw(
    text: &str,
    negative: bool,
    value: Float,
    suffix: Option<NumSuffix>,
) -> Option<String> {
    let suffix_len = suffix.map_or(0, |s| s.as_str().len());
    let body = &text[..text.len().saturating_sub(suffix_len)];
    let likely_canonical = suffix.is_none()
        && body.len() <= 12
        && !body.starts_with("0.000")
        && !body
            .as_bytes()
            .iter()
            .any(|&b| matches!(b, b'_' | b'e' | b'E'))
        && (!body.ends_with('0') || body.ends_with(".0"));
    if likely_canonical {
        return None;
    }
    let canonical = value.to_string();
    let canonical_body = canonical.strip_prefix('-').unwrap_or(&canonical);
    let canonical_neg = canonical.starts_with('-');
    if canonical_neg == negative && canonical_body == body {
        None
    } else {
        Some(format_signed_raw(text, negative))
    }
}

#[inline]
fn record_comment(
    comments: Option<&mut Vec<Comment>>,
    kind: CommentKind,
    start: usize,
    end: usize,
) {
    if let Some(list) = comments {
        list.push(Comment {
            kind,
            span: Span::new(start, end),
        });
    }
}

struct LexCursor<'a> {
    source_name: &'a str,
    input: &'a str,
    line: usize,
    col: u32,
    line_has_token: bool,
}

fn lex_block_comment(
    cur: &mut LexCursor<'_>,
    pos: usize,
    comments: Option<&mut Vec<Comment>>,
    errors: &mut Vec<ParseError>,
) -> usize {
    let mut err_cur = TokenErrCursor::new(cur.input, pos, cur.line, cur.col);
    let len = cur.input.len();
    let end = scan_block_comment_recover(cur.input, pos, |err| {
        let (err_line, err_col) = err_cur.line_col(err.start);
        errors.push(make_error_at(
            cur.source_name,
            Span::new(err.start, (err.start + 2).min(len)),
            err_line,
            err_col,
            err.to_string(),
            vec!["*/".to_owned()],
        ));
    });
    record_comment(comments, CommentKind::Block, pos, end);
    advance_line_col(
        &cur.input[pos..end],
        &mut cur.line,
        &mut cur.col,
        &mut cur.line_has_token,
        true,
    );
    end
}

fn lex_value_token(
    cur: &mut LexCursor<'_>,
    pos: usize,
    line_indent: &mut u32,
    toks: &mut Vec<Tok>,
    errors: &mut Vec<ParseError>,
) -> usize {
    let tok_col = cur.col;
    let is_line_start = !cur.line_has_token;
    if is_line_start {
        *line_indent = tok_col;
    }
    let (end, kind, ascii_single_line) =
        scan_token_recover(cur.source_name, cur.input, pos, cur.line, tok_col, errors);
    toks.push(Tok {
        kind,
        start: pos,
        end,
        col: tok_col,
        line_start: is_line_start,
        line_indent: *line_indent,
    });
    cur.line_has_token = true;
    if ascii_single_line {
        let delta = u32::try_from(end - pos).unwrap_or(u32::MAX);
        cur.col = cur.col.saturating_add(delta);
    } else {
        advance_line_col(
            &cur.input[pos..end],
            &mut cur.line,
            &mut cur.col,
            &mut cur.line_has_token,
            false,
        );
    }
    end
}

fn tokenize(
    source_name: &str,
    input: &str,
    mut comments: Option<&mut Vec<Comment>>,
    mode: LexMode,
) -> (Vec<Tok>, Vec<ParseError>) {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut pos = 0_usize;
    let mut cur = LexCursor {
        source_name,
        input,
        line: 1,
        col: 0,
        line_has_token: false,
    };
    let mut line_indent = 0_u32;
    let mut toks = Vec::with_capacity(len / 4 + 1);
    let mut errors = Vec::new();

    while pos < len {
        match bytes[pos] {
            b' ' => {
                let start = pos;
                pos += 1;
                while pos < len && bytes[pos] == b' ' {
                    pos += 1;
                }
                let delta = u32::try_from(pos - start).unwrap_or(u32::MAX);
                cur.col = cur.col.saturating_add(delta);
            }
            b'\t' => {
                errors.push(make_error_at(
                    source_name,
                    Span::new(pos, pos + 1),
                    cur.line,
                    usize::try_from(cur.col)
                        .unwrap_or(usize::MAX)
                        .saturating_add(1),
                    "tab character: FLN layout is indented with spaces",
                    vec!["space".to_owned()],
                ));
                if mode == LexMode::FailFast {
                    break;
                }
                pos += 1;
                cur.col = cur.col.saturating_add(1);
            }
            b'\n' => {
                pos += 1;
                cur.line += 1;
                cur.col = 0;
                cur.line_has_token = false;
            }
            b'\r' if bytes.get(pos + 1) == Some(&b'\n') => {
                pos += 2;
                cur.line += 1;
                cur.col = 0;
                cur.line_has_token = false;
            }
            b'/' if bytes.get(pos + 1) == Some(&b'/') => {
                let (end, kind) = scan_line_comment(input, pos).expect("starts with //");
                record_comment(comments.as_deref_mut(), kind, pos, end);
                advance_col_single_line(&input[pos..end], &mut cur.col);
                pos = end;
            }
            b'/' if bytes.get(pos + 1) == Some(&b'*') => {
                let err_before = errors.len();
                pos = lex_block_comment(&mut cur, pos, comments.as_deref_mut(), &mut errors);
                if mode == LexMode::FailFast && errors.len() > err_before {
                    break;
                }
            }
            _ => {
                let err_before = errors.len();
                pos = lex_value_token(&mut cur, pos, &mut line_indent, &mut toks, &mut errors);
                if mode == LexMode::FailFast && errors.len() > err_before {
                    break;
                }
            }
        }
    }

    toks.push(Tok {
        kind: TokKind::Eof,
        start: len,
        end: len,
        col: cur.col,
        line_start: !cur.line_has_token,
        line_indent: if cur.line_has_token {
            line_indent
        } else {
            cur.col
        },
    });
    (toks, errors)
}

fn scan_char_or_error(
    source_name: &str,
    input: &str,
    start: usize,
    tok_line: usize,
    tok_col: u32,
    errors: &mut Vec<ParseError>,
) -> (usize, TokKind, bool) {
    let mut err_cur = TokenErrCursor::new(input, start, tok_line, tok_col);
    if let Some(end) = scan_char_recover(input, start, |err| {
        let (err_line, err_col) = err_cur.line_col(err.start);
        errors.push(make_error_at(
            source_name,
            Span::new(err.start, err.end),
            err_line,
            err_col,
            err.to_string(),
            vec!["valid character escape".to_owned()],
        ));
    }) {
        (end, TokKind::Char, false)
    } else {
        let end = start + 1;
        errors.push(make_error_at(
            source_name,
            Span::new(start, end),
            tok_line,
            usize::try_from(tok_col)
                .unwrap_or(usize::MAX)
                .saturating_add(1),
            "invalid or unclosed character literal",
            vec!["character literal".to_owned()],
        ));
        (end, TokKind::Unknown, true)
    }
}

fn scan_string_outcome(outcome: StringScanOutcome) -> (usize, TokKind, bool) {
    match outcome {
        StringScanOutcome::Closed { end, style } => (end, TokKind::String(style), false),
        StringScanOutcome::Hole { end } => (end, TokKind::String(StringStyle::Standard), false),
    }
}

#[inline]
fn scan_token_recover(
    source_name: &str,
    input: &str,
    start: usize,
    tok_line: usize,
    tok_col: u32,
    errors: &mut Vec<ParseError>,
) -> (usize, TokKind, bool) {
    let bytes = input.as_bytes();
    match bytes[start] {
        b'(' => (start + 1, TokKind::LParen, true),
        b')' => (start + 1, TokKind::RParen, true),
        b'[' => (start + 1, TokKind::LBracket, true),
        b']' => (start + 1, TokKind::RBracket, true),
        b'{' => (start + 1, TokKind::LBrace, true),
        b'}' => (start + 1, TokKind::RBrace, true),
        b',' => (start + 1, TokKind::Comma, true),
        b';' => (start + 1, TokKind::Semi, true),
        b'=' => (start + 1, TokKind::Eq, true),
        b'-' => (start + 1, TokKind::Minus, true),
        b'.' if bytes.get(start + 1).is_some_and(u8::is_ascii_digit) => {
            let mut err_cur = TokenErrCursor::new(input, start, tok_line, tok_col);
            let scanned = scan_number_recover(input, start, |err| {
                let (err_line, err_col) = err_cur.line_col(err.start);
                errors.push(make_error_at(
                    source_name,
                    Span::new(err.start, err.end),
                    err_line,
                    err_col,
                    err.to_string(),
                    vec!["number with leading 0".to_owned()],
                ));
            });
            (scanned.end, TokKind::Number(scanned.kind), true)
        }
        b'.' => (start + 1, TokKind::Dot, true),
        b'0'..=b'9' => {
            let mut err_cur = TokenErrCursor::new(input, start, tok_line, tok_col);
            let scanned = scan_number_recover(input, start, |err| {
                let (err_line, err_col) = err_cur.line_col(err.start);
                errors.push(make_error_at(
                    source_name,
                    Span::new(err.start, err.end),
                    err_line,
                    err_col,
                    err.to_string(),
                    vec!["valid numeric literal".to_owned()],
                ));
            });
            (scanned.end, TokKind::Number(scanned.kind), true)
        }
        b'\'' => scan_char_or_error(source_name, input, start, tok_line, tok_col, errors),
        b'"' => {
            let mut err_cur = TokenErrCursor::new(input, start, tok_line, tok_col);
            scan_string_outcome(scan_string_recover(
                input,
                start,
                InterpolationMode::Reject,
                |err| {
                    let (err_line, err_col) = err_cur.line_col(err.start);
                    errors.push(make_error_at(
                        source_name,
                        Span::new(err.start, err.end),
                        err_line,
                        err_col,
                        err.to_string(),
                        vec!["valid string literal".to_owned()],
                    ));
                },
            ))
        }
        b'r' if raw_string_hashes(input, start).is_some() => {
            let mut err_cur = TokenErrCursor::new(input, start, tok_line, tok_col);
            scan_string_outcome(scan_raw_string_recover(input, start, |err| {
                let (err_line, err_col) = err_cur.line_col(err.start);
                errors.push(make_error_at(
                    source_name,
                    Span::new(err.start, err.end),
                    err_line,
                    err_col,
                    err.to_string(),
                    vec!["closing raw string delimiter".to_owned()],
                ));
            }))
        }
        b'a'..=b'z' | b'A'..=b'Z' | b'_' => scan_ascii_word(input, start),
        _ => {
            let ch = input[start..]
                .chars()
                .next()
                .expect("start is within input");
            let end = start + ch.len_utf8();
            errors.push(make_error_at(
                source_name,
                Span::new(start, end),
                tok_line,
                usize::try_from(tok_col)
                    .unwrap_or(usize::MAX)
                    .saturating_add(1),
                format!("unexpected character {ch:?}"),
                vec!["FLN token".to_owned()],
            ));
            (end, TokKind::Unknown, false)
        }
    }
}

#[inline]
fn scan_ascii_word(input: &str, start: usize) -> (usize, TokKind, bool) {
    let bytes = input.as_bytes();
    let first = bytes[start];
    let mut end = start + 1;
    while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
        end += 1;
    }
    let kind = if first.is_ascii_uppercase() {
        TokKind::Con
    } else {
        let word = &input[start..end];
        if word == "_" {
            TokKind::Keyword
        } else if is_numbered_placeholder(word) {
            TokKind::Placeholder
        } else {
            match Keyword::parse(word) {
                Some(Keyword::True) => TokKind::True,
                Some(Keyword::False) => TokKind::False,
                Some(kw) if kw.is_record_label() => TokKind::RecordLabelKw,
                Some(_) => TokKind::Keyword,
                None => TokKind::Ident,
            }
        }
    };
    (end, kind, true)
}

#[inline]
fn advance_col_single_line(slice: &str, col: &mut u32) {
    let delta = if slice.is_ascii() {
        u32::try_from(slice.len()).unwrap_or(u32::MAX)
    } else {
        u32::try_from(slice.chars().count()).unwrap_or(u32::MAX)
    };
    *col = col.saturating_add(delta);
}

#[inline]
fn advance_line_col(
    slice: &str,
    line: &mut usize,
    col: &mut u32,
    line_has_token: &mut bool,
    is_trivia: bool,
) {
    if !slice.as_bytes().contains(&b'\n') {
        advance_col_single_line(slice, col);
        return;
    }
    let mut newlines = 0_usize;
    for &b in slice.as_bytes() {
        if b == b'\n' {
            newlines += 1;
        }
    }
    *line += newlines;
    if let Some((_, tail)) = slice.rsplit_once('\n') {
        let delta = if tail.is_ascii() {
            u32::try_from(tail.len()).unwrap_or(u32::MAX)
        } else {
            u32::try_from(tail.chars().count()).unwrap_or(u32::MAX)
        };
        *col = delta;
        *line_has_token = !is_trivia;
    }
}

struct TokenErrCursor<'a> {
    input: &'a str,
    tok_start: usize,
    tok_line: usize,
    tok_col_1based: usize,
    last_off: usize,
    line: usize,
    col: usize,
}

impl<'a> TokenErrCursor<'a> {
    fn new(input: &'a str, tok_start: usize, tok_line: usize, tok_col: u32) -> Self {
        let col = usize::try_from(tok_col)
            .unwrap_or(usize::MAX)
            .saturating_add(1);
        Self {
            input,
            tok_start,
            tok_line,
            tok_col_1based: col,
            last_off: tok_start,
            line: tok_line,
            col,
        }
    }

    fn line_col(&mut self, offset: usize) -> (usize, usize) {
        let mut target = offset.clamp(self.tok_start, self.input.len());
        while target > self.tok_start && !self.input.is_char_boundary(target) {
            target -= 1;
        }
        if target < self.last_off {
            self.last_off = self.tok_start;
            self.line = self.tok_line;
            self.col = self.tok_col_1based;
        }
        if target > self.last_off {
            let slice = &self.input[self.last_off..target];
            if slice.is_ascii() {
                for &b in slice.as_bytes() {
                    if b == b'\n' {
                        self.line += 1;
                        self.col = 1;
                    } else {
                        self.col += 1;
                    }
                }
            } else {
                for ch in slice.chars() {
                    if ch == '\n' {
                        self.line += 1;
                        self.col = 1;
                    } else {
                        self.col += 1;
                    }
                }
            }
            self.last_off = target;
        }
        (self.line, self.col)
    }
}

fn make_error_at(
    source_name: &str,
    span: Span,
    line: usize,
    column: usize,
    message: impl Into<String>,
    expected: Vec<String>,
) -> ParseError {
    ParseError {
        source_name: source_name.to_owned(),
        span,
        line,
        column,
        message: message.into(),
        expected,
    }
}

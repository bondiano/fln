# AST, Parsing, Diagnostics, and Pretty-Printing

Reference and usage guide for the core AST types, spanned AST, layout-aware parser, diagnostic
renderer, and formatter exported from `fln` (implemented in `fln-ast`). `fln-ast` supports
`#![no_std]` + `alloc` when compiled with `default-features = false` (the default `std` feature
adds `std::error::Error` impls and `std`-backed helpers).

## AST Data Model

[`Value`] covers all 11 FLN data forms:

| FLN syntax | Rust variant | Backing type |
| --- | --- | --- |
| `()` | `Value::Unit` | unit |
| `true`, `false` | `Value::Bool(bool)` | `bool` |
| `42`, `-7`, `0xFF`, `1_000` | `Value::Int(i128)` | `i128` |
| `42n`, `-10n`, `0xFFn` | `Value::BigInt(BigInt)` | canonical decimal `BigInt` |
| `3.14`, `-1.5e-3`, `42.0` | `Value::Float(Float)` | `Float` (`f64` wrapper) |
| `'a'`, `'\n'`, `'\u{1F680}'` | `Value::Char(char)` | `char` |
| `"hi"`, `r#"raw"#`, `"""..."""` | `Value::String(String)` | `String` |
| `(a,)`, `(a, b)` | `Value::Tuple(FlnTuple)` | `Vec<Value>` (len >= 1) |
| `[a, b]` | `Value::List(FlnList)` | `Vec<Value>` |
| `{ a = 1; b = "x" }` | `Value::Record(FlnRecord)` | `BTreeMap<String, Value>` |
| `None`, `Some 42`, `App.User "Ada"` | `Value::Constructor(Constructor)` | `{ path, name, args }` |

Collection helpers `mk_list`, `mk_tuple`, and `mk_record` build the corresponding variants from
any `IntoIterator`. Both `Value` and `SpannedValue` provide typed accessors (`is_unit`, `as_bool`,
`as_int`, `as_bigint`, `as_float`, `as_char`, `as_str`, `as_tuple`, `as_list`, `as_record`,
`as_constructor`, `get(field)`), plus consuming helpers (`into_string`, `into_tuple`, `into_list`,
`into_record`, `into_constructor` on `Value`; `into_parts`, `take_kind` on `SpannedValue`).
`Value`, `SpannedValue`, and `Doc` all implement iterative `Drop` so deeply nested trees never
overflow the call stack on destruction.

### Spanned AST, Diagnostics, Resource Limits, and Error Recovery

For configs, manifests, and tooling that require exact source locations, `parse_spanned` and
`parse_spanned_recover` produce [`SpannedValue`] trees carrying byte [`Span`]s on every expression,
record key (`SpannedField`), and constructor path segment (`SpannedConstructor`), while preserving
explicit numeric suffixes (`i8`..`u64`, `f32`), non-canonical numeric spellings (`0xFF`, `1_000`,
`1.5e-3`, `0.1f32`, `10_000n`), character escape spellings (`'\u{41}'`), string literal styles
(`StringStyle`: `"..."`, `r#"..."#`, `"""..."""`), and source record field order. Both `Value` and
`SpannedValue` implement `core::str::FromStr`, `Display`, and `Hash`.

`LineIndex` precomputes newline offsets once in `O(n)` and maps arbitrary byte offsets to 1-based
`LineCol { line, column }` in `O(log lines)`. `render_diagnostic` and `ParseError::render(source)`
format rustc-style `file:line:col` snippets with `^^^` carets and expected-token notes.

All parsing entry points also offer `*_with_limits` variants (`parse_text_with_limits`,
`parse_spanned_with_limits`, `parse_spanned_recover_with_limits`, and `Parser::with_limits`)
accepting [`ParseLimits`] (`max_depth`, `max_nodes`, `max_collection_len`, `max_input_size`;
defaults match Flick's `Fln.default_limits`: `200`, `100_000`, `10_000`, and `16 MiB`). The
fail-fast lexer stops on the first lexical error in linear `O(n)` time, and error-recovering
lexing tracks line offsets in `O(n)`.

## Ordering Semantics

`Value`, `Constructor`, `BigInt`, and `Float` all implement total `Eq`, `Ord`, and `Hash`:

- **`Value` order**: variants sort in declaration order (`Unit < Bool < Int < BigInt < Float <
  Char < String < Tuple < List < Record < Constructor`).
- **`BigInt` order**: canonicalized (`-0` becomes `0`, leading zeros stripped) and compared by
  true numeric magnitude and sign, not lexicographic string order.
- **`Float` order**: `-0.0` and `+0.0` compare and hash identically; all `NaN` bit patterns
  compare equal and greater than `+inf`. Use `Float::try_new` when finite values must be enforced.

## Strict Flick Subset Rules

Every document parsed by `fln` and every document produced by `render_text` or `pretty_text` (for
finite floats and Flick-sized integers) is a valid Flick expression:

- **Indentation and tabs**: tabs (`\t`) are rejected outside strings and comments. `{ ... }`
  records use `;` separators or Flick offside alignment anchored to the column of the first field.
  Inside `(...)` and `[...]`, non-closing lines must stay indented past column 0 and at least at
  the enclosing aligned block column, matching `flick-syntax`.
- **Negative numbers as constructor arguments**: `-42`, `-1.5`, and `-10n` are valid in full value
  positions (`[-1, -2]`, `{ x = -1 }`, `(-1)`), but must be parenthesized as constructor arguments
  (`Point (-1) (-2)`, never `Point -1`).
- **Qualified constructors**: module segments are written without spaces around `.` and every
  segment must start with an uppercase ASCII letter (`App.Auth.User`).
- **Record fields**: field names must be valid Flick record labels (lowercase identifiers,
  uppercase names, or `orelse`/`catch`/`echo`/`todo`); other Flick reserved keywords, numbered
  placeholders (`_1`, `_0`, `_01`, `_256`, ...), and duplicate fields are rejected.
- **Characters & strings**: `'a'`, `'\n'`, `'\u{...}'`, `"..."`, `r#"..."#`, and dedented
  `"""..."""` follow Flick escape rules; `\{...}` interpolation is rejected.
- **Comments**: `//`, `///`, and nested `/* ... */` are skipped anywhere between tokens.

## Rendering and Pretty-Printing

- `render_text(&value)` / `render_spanned_text(&spanned)`: single-line unbounded output.
- `pretty_text(&value)` / `pretty_spanned_text(&spanned)`: Wadler-Lindig layout targeting 80
  columns (`DEFAULT_LINE_WIDTH`), with `LayoutOptions::flick()` matching Flick's 100-column
  formatter (`FLICK_LINE_WIDTH`), `PageWidth::Unbounded` respecting forced line breaks around
  comments, 2-space indentation, `{`-hugging constructor records (`App.Config {`), lazy
  indentation without trailing spaces, and `Doc::write_pretty` streaming.
- `try_render_text(&value, mode)` / `try_pretty_text(&value, options, mode)` and spanned siblings
  `try_render_spanned_text` / `try_pretty_spanned_text`: fallible rendering validating finite
  floats, non-empty tuples (`RenderError::EmptyTuple`), valid record field names, unique spanned
  record fields, valid constructor names and module segments, compatible/in-range numeric suffixes
  including `f32` overflow (`RenderError::InvalidNumberSuffix`), consistent preserved raw literals
  (`RenderError::InvalidRawLiteral`, `RenderMode::Fln`), plus Flick fixed-width integer bounds
  `i64::MIN..=u64::MAX` (`RenderMode::StrictFlick`).
- `format_text(name, src)`, `format_text_with_options(name, src, options)`, and
  `format_text_with_limits(name, src, options, limits)`: format FLN source text while preserving
  all `//`, `///`, and nested `/* ... */` comments, source field order, numeric suffixes and radix/
  separator formatting, character escapes, raw strings (`r#"..."#`), and re-indented multi-line
  strings (`"""..."""`). Comment scanning helpers `collect_comments` and `contains_comments` skip
  both string and Flick character literals (`'"'`, `'\''`).
- `pretty_with_header`, `try_pretty_with_header`, `pretty_spanned_with_header`, and
  `try_pretty_spanned_with_header`: prefix generated documents with `//` header comments, splitting
  embedded `\n` / `\r\n` safely so header lines can never inject un-commented FLN tokens.

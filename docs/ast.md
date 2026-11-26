# AST, Parsing, and Pretty-Printing

Reference and usage guide for the core AST types, spanned AST, layout-aware parser, and formatter
exported from `fln` (implemented in `fln-ast`).

## AST Data Model

[`Value`] covers all 10 FLN data forms:

| FLN syntax | Rust variant | Backing type |
| --- | --- | --- |
| `()` | `Value::Unit` | unit |
| `true`, `false` | `Value::Bool(bool)` | `bool` |
| `42`, `-7`, `0xFF`, `1_000` | `Value::Int(i128)` | `i128` |
| `42n`, `-10n`, `0xFFn` | `Value::BigInt(BigInt)` | canonical decimal `BigInt` |
| `3.14`, `-1.5e-3`, `42.0` | `Value::Float(Float)` | `Float` (`f64` wrapper) |
| `"hi"`, `r#"raw"#`, `"""..."""` | `Value::String(String)` | `String` |
| `(a,)`, `(a, b)` | `Value::Tuple(FlnTuple)` | `Vec<Value>` (len >= 1) |
| `[a, b]` | `Value::List(FlnList)` | `Vec<Value>` |
| `{ a = 1; b = "x" }` | `Value::Record(FlnRecord)` | `BTreeMap<String, Value>` |
| `None`, `Some 42`, `App.User "Ada"` | `Value::Constructor(Constructor)` | `{ path, name, args }` |

Collection helpers `mk_list`, `mk_tuple`, and `mk_record` build the corresponding variants from
any `IntoIterator`.

### Spanned AST and Error Recovery

For configs, manifests, and tooling that require exact source locations, `parse_spanned` and
`parse_spanned_recover` produce [`SpannedValue`] trees carrying byte [`Span`]s on every expression,
record key (`SpannedField`), and constructor path segment (`SpannedConstructor`), while preserving
explicit numeric suffixes (`i8`..`u64`, `f32`) and source record field order.

## Ordering Semantics

`Value`, `Constructor`, `BigInt`, and `Float` all implement total `Eq`, `Ord`, and `Hash`:

- **`Value` order**: variants sort in declaration order (`Unit < Bool < Int < BigInt < Float <
  String < Tuple < List < Record < Constructor`).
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
  uppercase names, or `orelse`/`catch`/`echo`/`todo`); other Flick reserved keywords and duplicate
  fields are rejected.
- **Strings**: `"..."`, `r#"..."#`, and dedented `"""..."""` follow Flick escape rules; `\{...}`
  interpolation is rejected.
- **Comments**: `//`, `///`, and nested `/* ... */` are skipped anywhere between tokens.

## Rendering and Pretty-Printing

- `render_text(&value)` / `render_spanned_text(&spanned)`: single-line unbounded output.
- `pretty_text(&value)` / `pretty_spanned_text(&spanned)`: Wadler-Lindig layout targeting 80
  columns (`DEFAULT_LINE_WIDTH`), with `LayoutOptions::flick()` matching Flick's 100-column
  formatter (`FLICK_LINE_WIDTH`), 2-space indentation, `{`-hugging constructor records
  (`App.Config {`), lazy indentation without trailing spaces, and `Doc::write_pretty` streaming.
- `try_render_text(&value, mode)` / `try_pretty_text(&value, options, mode)`: fallible rendering
  rejecting non-finite floats (`RenderMode::Fln`) and out-of-range fixed integers
  (`RenderMode::StrictFlick`).
- `pretty_with_header(&value, header_lines, options)`: prefixes generated documents with `//`
  header comments.

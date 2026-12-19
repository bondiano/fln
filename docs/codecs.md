# Encoding and Decoding (`ToFln` / `FromFln` / `FromSpannedFln`)

Guide and reference for converting between Rust types and FLN values via `fln::codec`,
`fln::spanned_codec`, and `fln::error`.

## Top-Level Entry Points

- `encode_text(&value)` / `encode_pretty(&value)` convert any `T: ToFln` to AST and render it on a
  single line or with default 80-column layout.
- `try_encode_text(&value, mode)` / `try_encode_pretty(&value, options, mode)` validate the encoded
  AST under [`RenderMode`] before rendering, returning `Result<String, RenderError>`.
- `decode_text::<T>(source_name, source)` and `decode_text_with_limits::<T>(..., limits)` parse
  FLN text and decode it via `FromFln`, returning `Result<T, fln::Error>`
  (`Error::Parse(ParseError)` or `Error::Decode(DecodeError)`).
- `decode_text_all::<T>` / `decode_text_all_with_limits::<T>` and
  `decode_spanned_all::<T>` / `decode_spanned_all_with_limits::<T>` decode via
  `FromFln::parse_fln_all` / `FromSpannedFln::parse_spanned_fln_all`, returning
  `Result<T, fln::Errors>` (`Errors::Parse(ParseError)` or `Errors::Decode(DecodeErrors)`) with
  every sibling field, element, argument, and unknown-field error collected in one pass.
- `decode_spanned::<T>(source_name, source)` and `decode_spanned_with_limits::<T>(..., limits)`
  parse into [`SpannedValue`] and decode via `FromSpannedFln`, populating [`Spanned<T>`] fields
  and attaching byte [`Span`]s and [`PathSegment`] trails to `DecodeError`.
- `from_fln::<T>(&ast)` / `from_fln_all::<T>(&ast)` and `from_spanned_fln::<T>(&spanned)` /
  `from_spanned_fln_all::<T>(&spanned)` decode already-parsed ASTs.

## Built-In Type Mappings

| Rust type | FLN representation | Notes |
| --- | --- | --- |
| `Value` / `SpannedValue` | unchanged | Identity codecs |
| `Spanned<T>` | same as `T` | `FromSpannedFln` only; attaches exact source byte `Span` |
| `std::convert::Infallible` | uninhabited | Always fails on decode |
| `()` | `()` | Unit |
| `bool` | `true` / `false` | |
| `i8`, `i16`, `i32`, `i64`, `i128`, `isize`, `u8`, `u16`, `u32`, `u64`, `usize` | `42` | Checks target bounds via `TryFrom<i128>` |
| `u128` | `42` or `340282...n` | Encodes as `Int` within `i128::MAX` and `BigInt` above; decodes from either |
| `BigInt` | `42n` | Arbitrary-precision integer |
| `f32`, `f64` | `42.0` | |
| `String`, `Box<str>`, `&str`*, `Cow<str>`* | `"..."` | |
| `char` | `"c"` | 1-character Flick string |
| `Option<T>` | `None` / `Some x` | Preserves nested `Option<Option<T>>` unambiguously |
| `Result<T, E>` | `Ok x` / `Err e` | |
| `Vec<T>`, `LinkedList<T>`, `[T; N]`*, `&[T]`* | `[a, b, c]` | |
| `BTreeSet<T>`, `HashSet<T>` | `Set [a, b]` | Decodes `Set [...]` or bare `[...]` |
| `BTreeMap<K, V>`, `HashMap<K, V>` | `Map [(k, v)]` | Decodes `Map [...]`, bare `[(k, v)]`, or `{ k = v }` (including `Spanned<String>` keys) |
| `(A,)` .. `(A, ..., L)` (arity 1..=12) | `(a,)`, `(a, b, ...)` | Native FLN tuples, exact arity |
| `uuid::Uuid` (`uuid` feature) | `Uuid "..."` | Decodes `Uuid "..."` or bare `"..."` |
| `chrono::DateTime<Utc>` (`chrono` feature) | `Instant "1985-04-12T23:20:50.52Z"` | Formats RFC 3339 `Z`; decodes `Instant "..."` or bare RFC 3339 / `UTC`-suffixed strings |

Types marked `*` implement `ToFln` only. `&T`, `Box<T>`, and `Cow<'_, T>` delegate to `T::to_fln`.

## Decoder Combinators and Strict Records

Every combinator returns `DecodeResult<T>` (`Result<T, DecodeError>`) and composes with `?`:

- **Primitive guards**: `with_unit`, `with_bool`, `with_int`, `with_integral`, `with_bigint`,
  `with_float`, `with_fractional`, `with_string`.
- **Container guards**: `with_tuple`, `with_list`, `with_record`, `with_record_exact`, plus
  spanned counterparts `with_spanned_tuple`, `with_spanned_list`, `with_spanned_record`,
  `with_spanned_record_exact`.
- **Strict record decoders**: `RecordDecoder` and `SpannedRecordDecoder` track accessed keys,
  support repeatable aliases (`field_aliases`, `field_opt_aliases`, `*_all`), and reject unknown
  fields (`finish` / `finish_all -> Result<(), DecodeErrors>`) with exact key spans and field paths.
- **Constructor guards**: `with_constructor`, `with_qualified_constructor`, `with_any_constructor`,
  and `with_spanned_*` equivalents.
- **Indexing and field helpers**: `arg_get`, `spanned_arg_get`, `list_get`, `tuple_get`,
  `field_get`, `field_get_opt`, `field_get_with`.
- **Alternatives**: `alt(first, || second)` runs `second` lazily on failure and accumulates
  expected labels from both branches.

## Optional `serde` Integration (`feature = "serde"`)

Enable the opt-in `serde` feature (`fln = { version = "0.3", features = ["serde"] }`) to convert
any `serde::Serialize` / `serde::Deserialize` type via `fln::serde`:

- `fln::serde::to_value(&v)` / `fln::serde::from_value(&ast)` convert to/from `Value`.
- `fln::serde::from_spanned_value(&spanned)` and `fln::serde::from_spanned_str(name, src)` decode
  with exact byte `Span`s and `PathSegment` trails on errors, and populate `Spanned<T>` fields and
  `BTreeMap<Spanned<String>, Spanned<V>>` keys.
- `fln::serde::to_string(&v)`, `to_string_pretty(&v)`, `to_string_with_options(&v, opts)`, and
  `to_string_strict(&v, opts)` render FLN text while validating finite floats (and Flick integer
  bounds in strict mode).
- `fln::serde::from_str(name, src)` and `from_str_with_limits(name, src, limits)` parse and
  deserialize unspanned FLN text (`from_spanned_str_with_limits` does the same for spanned text).

Mapping highlights:

- Structs render as records `{ field = value }` (validating each field name as a Flick record
  label). Maps render as records when all keys are unique valid record labels (including
  `#[serde(flatten)]` structs) and fall back to `Map [(k, v), ...]` for arbitrary or non-string
  keys.
- PascalCase (and `Mod.Variant`) enum variants render as native Flick constructors; lowercase or
  kebab-case variants render as strings or single-entry records/maps.
- `Option<T>` renders as `None` / `Some x`, and deserializes `None`, `Some x`, or bare `x`.
- `fln-ast` also implements `Serialize` / `Deserialize` for `Span`, `Spanned<T>`, `BigInt`,
  `Float`, and `Value` when `serde` is enabled.

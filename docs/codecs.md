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
- **Diagnostic rendering**: `Error::render`, `Errors::render`, `DecodeError::render`,
  `DecodeErrors::render`, and `SerdeError::render` accept `(source_name, source)` and emit
  rustc-style `file:line:col` caret snippets whenever a source span is available.

## Built-In Type Mappings

| Rust type | FLN representation | Notes |
| --- | --- | --- |
| `Value` / `SpannedValue` | unchanged | Full `ToFln` + `FromFln` / `FromSpannedFln` |
| `Spanned<T>` | same as `T` | Implements `ToFln` (delegates to inner `T`) and `FromSpannedFln` (attaches source byte `Span`) |
| `Span` | `{ start = 0; end = 5 }` | Encodes as record; decodes record or 2-tuple `(start, end)` |
| `Float` | `42.0` | Ordered finite float wrapper |
| `std::convert::Infallible` | uninhabited | Always fails on decode |
| `()`, `PhantomData<T>` | `()` | Unit |
| `bool` | `true` / `false` | |
| `i8`, `i16`, `i32`, `i64`, `i128`, `isize`, `u8`, `u16`, `u32`, `u64`, `usize` | `42` | Checks target bounds via `TryFrom<i128>` |
| `NonZeroI8`..`NonZeroI128`, `NonZeroIsize`, `NonZeroU8`..`NonZeroU128`, `NonZeroUsize` | `42` | Rejects `0` on decode |
| `u128` | `42` or `340282...n` | Encodes as `Int` within `u64::MAX` and `BigInt` above; decodes from either |
| `BigInt` | `42n` | Arbitrary-precision integer |
| `f32`, `f64` | `42.0` | `f32` rejects out-of-range values rather than overflowing to infinity |
| `char` | `'c'` | Encodes as `Value::Char`; decodes both `'c'` and legacy 1-char `"c"` |
| `String`, `Box<str>`, `Arc<str>`, `Rc<str>`, `Cow<'_, str>`, `&str`* | `"..."` | |
| `Option<T>` | `None` / `Some x` | Preserves nested `Option<Option<T>>` unambiguously |
| `Result<T, E>` | `Ok x` / `Err e` | Preserves inner argument errors and spans |
| `Box<T>`, `Arc<T>`, `Rc<T>`, `Cow<'_, T>`, `&T`* | same as `T` | Enables recursive `Box<Self>` ADTs in derives |
| `Vec<T>`, `VecDeque<T>`, `LinkedList<T>`, `Box<[T]>`, `Arc<[T]>`, `Rc<[T]>`, `[T; N]`, `&[T]`* | `[a, b, c]` | `[T; N]` checks exact length on decode |
| `BTreeSet<T>`, `HashSet<T>` | `Set [a, b]` | Decodes `Set [...]` or bare `[...]` |
| `BTreeMap<K, V>`, `HashMap<K, V>` | `Map [(k, v)]` | Decodes `Map [...]`, bare `[(k, v)]`, or `{ k = v }` (including `Spanned<String>` keys) |
| `(A,)` .. `(A, ..., L)` (arity 1..=12) | `(a,)`, `(a, b, ...)` | Native FLN tuples, exact arity |
| `IpAddr`, `Ipv4Addr`, `Ipv6Addr`, `SocketAddr`, `SocketAddrV4`, `SocketAddrV6` | `"127.0.0.1"` / `"127.0.0.1:8080"` | Standard `Display` / `FromStr` representation |
| `uuid::Uuid` (`uuid` feature) | `Uuid "..."` | Decodes `Uuid "..."` or bare `"..."` |
| `chrono::DateTime<Utc>` (`chrono` feature) | `Instant "1985-04-12T23:20:50.52Z"` | Formats RFC 3339 `Z`; decodes `Instant "..."` or bare RFC 3339 / `UTC`-suffixed strings |

Types marked `*` implement `ToFln` only.

## Flatten Traits (`FlattenToFln`, `FlattenFromFln`, `FlattenFromSpannedFln`)

Types usable with `#[fln(flatten)]` implement the explicit flatten traits rather than panicking at
runtime:

- `#[derive(ToFln)]` / `#[derive(FromFln)]` / `#[derive(FromSpannedFln)]` automatically emit
  `Flatten*` impls for plain named-field structs.
- Built-in impls cover `Option<T: Flatten*>`, `Box<T>`, `Arc<T>`, `Rc<T>`, `&T` (`FlattenToFln`),
  and string-keyed `BTreeMap` / `HashMap` (with `String` or `Spanned<String>` keys, consuming all
  remaining unvisited fields).

## Decoder Combinators and Strict Records

Every combinator returns `DecodeResult<T>` (`Result<T, DecodeError>`) and composes with `?`:

- **Primitive guards**: `with_unit`, `with_bool`, `with_int`, `with_integral`, `with_bigint`,
  `with_float`, `with_fractional`, `with_char`, `with_string`, plus `with_spanned_char`.
- **Container guards**: `with_tuple`, `with_list`, `with_record`, `with_record_exact`, plus
  spanned counterparts `with_spanned_tuple`, `with_spanned_list`, `with_spanned_record`,
  `with_spanned_record_exact`.
- **Strict record decoders**: `RecordDecoder` and `SpannedRecordDecoder` share symmetric methods
  (`field`, `field_opt`, `field_with`, `field_opt_with`, `field_aliases`, `field_opt_aliases`,
  `field_aliases_with`, `field_opt_aliases_with`, `*_all`, `contains_any`, `remaining_entries`,
  `unknown_field_errors`, `finish`, `finish_all`).
- **Constructor guards**: `with_constructor`, `with_qualified_constructor`, `with_any_constructor`,
  and `with_spanned_*` equivalents.
- **Indexing and field helpers**: `arg_get`, `spanned_arg_get`, `list_get`, `tuple_get`,
  `field_get`, `field_get_opt`, `field_get_with`.
- **Alternatives**: `alt(first, || second)` runs `second` lazily on failure and preserves the
  deeper inner error (`DecodeError::combine`) instead of letting a surface branch mismatch
  overwrite inner field/argument errors.

## Optional `serde` Integration (`feature = "serde"`)

Enable the opt-in `serde` feature (`fln = { version = "0.4", features = ["serde"] }`) to convert
any `serde::Serialize` / `serde::Deserialize` type via `fln::serde`:

- `fln::serde::to_value(&v)` / `fln::serde::from_value::<'de, T>(&'de ast)` convert to/from
  `Value` (supports zero-copy `&'de str` borrowing without `DeserializeOwned`).
- `fln::serde::from_spanned_value::<'de, T>(&'de spanned)` and
  `fln::serde::from_spanned_str(name, src)` decode with exact byte `Span`s and `PathSegment`
  trails on errors (renderable via `SerdeError::render`), support zero-copy `&'de str`, and
  populate `Spanned<T>` fields and `BTreeMap<Spanned<String>, Spanned<V>>` keys.
- `fln::serde::to_string(&v)`, `to_string_pretty(&v)`, `to_string_with_options(&v, opts)`, and
  `to_string_strict(&v, opts)` render FLN text while validating finite floats (and Flick integer
  bounds in strict mode).
- `fln::serde::from_str(name, src)` and `from_str_with_limits(name, src, limits)` parse and
  deserialize unspanned FLN text (`from_spanned_str_with_limits` does the same for spanned text).

Mapping highlights:

- Structs render as records `{ field = value }` (validating each field name as a Flick record
  label). Maps render as records when all keys are unique valid record labels (including
  `#[serde(flatten)]` structs) and fall back to deterministically sorted `Map [(k, v), ...]` for
  arbitrary or non-string keys.
- Tuples, tuple structs, fixed arrays, and `Span` enforce exact element counts on decode.
- `char` serializes as `'c'` and deserializes both `'c'` and legacy `"c"`; `f32` rejects overflow.
- `Set [...]` is handled by `deserialize_any` (supporting `#[serde(untagged)]` / `flatten`), and
  enum variants named `Map` are not intercepted by `Map [(k, v)]` deserialization.
- PascalCase (and `Mod.Variant`) enum variants render as native Flick constructors; lowercase or
  kebab-case variants render as strings or single-entry records/maps.
- `Option<T>` renders as `None` / `Some x`, and deserializes `None`, `Some x`, or bare `x`.
- `fln-ast` also implements `Serialize` / `Deserialize` for `Span`, `Spanned<T>`, `BigInt`,
  `Float`, and `Value` when `serde` is enabled.

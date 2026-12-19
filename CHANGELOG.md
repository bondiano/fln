# Changelog

All notable changes to `fln` (`fln`, `fln-ast`, `fln-literals`, `fln-macros`, `fln-cli`) are
documented in this file.

## [0.4.0] - 2026-12-19

### Breaking Changes

- **Native Flick character literals (`fln-ast`, `fln`)**:
  - Added `Value::Char(char)`, `SpannedValueKind::Char { value: char, raw: Option<String> }`,
    and `ValueF::Char(char)` (`'a'`, `'\n'`, `'\u{1F680}'`).
  - `char` now encodes to `Value::Char` (`'c'`) in `ToFln` and `fln::serde::to_value` /
    `to_string` (while `FromFln`, `FromSpannedFln`, and `fln::serde` still decode both `'c'` and
    legacy 1-character `"c"` strings for backward compatibility).
- **`fln-literals` (`NumberErrorKind`)**:
  - Added `NumberErrorKind::MissingDigits` for empty or non-digit numeric prefixes (`""`, `"e5"`,
    `"n"`, `"i32"`).
- **`fln-ast` (`Value`, `SpannedValue`)**:
  - `Value` and `SpannedValue` now implement iterative `Drop` to prevent stack overflow when
    dropping deeply nested ASTs. Moving fields out by value via pattern matching requires using
    `&value` or the new consuming helpers (`Value::into_*`, `SpannedValue::into_parts`).
- **`fln` (`#[fln(flatten)]`)**:
  - `#[fln(flatten)]` now requires `FlattenToFln` / `FlattenFromFln` / `FlattenFromSpannedFln`
    (automatically implemented for derived named structs, `Option<T>`, smart pointers, and
    string-keyed maps), turning invalid flatten targets into compile-time errors instead of runtime
    panics.

### Added

- **Command-line tool (`fln-cli`)**:
  - New `fln-cli` crate shipping the `fln` binary with `fln fmt [--check] [--stdout] [--flick]
    [--width N]`, `fln check [--strict-flick]`, `fln to-json [--compact]`, and `fln from-json
    [--compact] [--flick] [--width N] [--strict-flick]`, supporting files, stdin, `ParseLimits`
    flags, and rustc-style caret diagnostics.
- **`#![no_std]` + `alloc` support (`fln-literals`, `fln-ast`)**:
  - `fln-literals` is unconditionally `#![no_std]` + `alloc`.
  - `fln-ast` is `#![no_std]` + `alloc` under `default-features = false` (default `std` feature
    retains full `std::error::Error` impls).
- **Line indexing & rustc-style diagnostics (`fln-ast`, `fln`)**:
  - Added `LineIndex`, `LineCol`, `render_diagnostic`, `render_diagnostic_with_index`, and
    `.render(...)` / `.render_with_index(...)` methods on `ParseError`, `DecodeError`,
    `DecodeErrors`, `Error`, `Errors`, and `SerdeError` producing `file:line:col` source snippets
    with `^^^` carets and expected-token notes.
- **AST ergonomics (`fln-ast`)**:
  - Added typed accessors (`is_unit`, `as_bool`, `as_int`, `as_bigint`, `as_float`, `as_char`,
    `as_str`, `as_tuple`, `as_list`, `as_record`, `as_constructor`, `get`) and consuming helpers
    (`into_*`, including `into_bigint`) on `Value` and `SpannedValue`, `Display` and `Hash` on
    `SpannedValue`, iterative `Drop` on `Value`/`SpannedValue`/`Doc`, iterative
    `SpannedValue::to_value` / `into_value`, and `pretty_spanned_with_header` /
    `try_pretty_with_header` / `try_pretty_spanned_with_header`.
- **Codec & `serde` parity (`fln`)**:
  - Added `ToFln` for `Spanned<T>` and `SpannedValue` (allowing simultaneous
    `#[derive(ToFln, FromSpannedFln)]` on spanned structs).
  - Added full `ToFln` / `FromFln` / `FromSpannedFln` impls for `Box<T>`, `[T; N]`, `Cow<'_, T>`,
    `Arc<T>`, `Rc<T>`, `Box<[T]>`, `Arc<[T]>`, `Rc<[T]>`, `Arc<str>`, `Rc<str>`, `VecDeque<T>`,
    all `NonZero*` integer types, `IpAddr`/`Ipv4Addr`/`Ipv6Addr`/`SocketAddr`/`SocketAddrV4`/
    `SocketAddrV6`, `PhantomData<T>`, `Float`, and `Span`, plus `with_char` / `with_spanned_char`.
  - Added `FlattenToFln`, `FlattenFromFln`, and `FlattenFromSpannedFln` traits supporting
    `Option<T>`, multiple flattened fields, catch-all maps, and `deny_unknown_fields`.
  - Relaxed `fln::serde::from_value` and `from_spanned_value` from `DeserializeOwned` to
    `Deserialize<'de>` for zero-copy `&str` deserialization.
- **Fallible & spanned recursion schemes (`fln::functor`)**:
  - Added `try_cata`, `try_cata_owned`, `try_para`, `try_ana`, `try_hylo`, plus `SpannedValueF`,
    `SpannedValueKindF`, `SpannedFieldF`, `project_spanned_ref`, `cata_spanned`,
    `try_cata_spanned`, `para_spanned`, and `try_para_spanned` (all implemented iteratively to
    handle arbitrarily deep ASTs without stack overflow).
- **Testing, fuzzing, and CI/release automation**:
  - Added `trybuild` UI compile-fail tests (`crates/fln/tests/macro_ui.rs`) and `derive.rs`
    integration suite covering `fln-macros` error branches and edge cases.
  - Expanded `fuzz/` with `PageWidth::Unbounded` / narrow / ribbon cases in `format_roundtrip`,
    span-boundary invariants in `parse_recover`, and new `validate_render` and `serde_roundtrip`
    fuzz targets.
  - Added multi-OS CI matrix (`ubuntu-latest`, `macos-latest`, `windows-latest`), `just no-std`,
    `just package-check`, nightly `fuzz-check` CI job, and `.github/workflows/release.yml` for
    ordered crates.io publishing and GitHub Releases.

### Fixed

- **Linear-time lexer (`fln-ast`)**: eliminated `O(N²)` DoS on inputs filled with invalid bytes
  (such as `\t`) by stopping immediately in fail-fast mode and tracking line offsets incrementally
  during error-recovering lexing.
- **Formatter & printer edge cases (`fln-ast`)**:
  - Fixed `format_text_with_options(..., PageWidth::Unbounded)` dropping `NestIfBroken` indentation
    on constructors and records containing comments.
  - Fixed `push_inline_or_eol_comments` gluing multiple trailing comments inside `(...)` onto one
    line (preventing `// c1` from swallowing subsequent `// c2` or `/* c2 */`).
  - Fixed `comment_doc` idempotency for inline multi-line block comments following multi-line raw
    strings (`r#"\n"# /* ... */`) and bare-`\r` lines in block comments.
  - Fixed `collect_comments` and `contains_comments` to skip Flick character literals like `'"'`.
  - Fixed `validate_spanned_renderable` to reject `f32`-overflowing `NumSuffix::Float32` literals
    (e.g. `1e50f32`).
  - Fixed `pretty_with_header` to split embedded `\n` / `\r\n` inside header lines.
- **Literal scanner/decoder edge cases (`fln-literals`)**:
  - Fixed `scan_number` accepting empty strings, `"e5"`, `"n"`, and `"i32"`; fixed `010n` to
    report `InvalidBigInt`; tightened numeric decoders (`number_value`, `float32_value`,
    `integer_value`, `unsigned_integer_value`, `bigint_*`).
  - Fixed `char_literal_end` crossing `'` on unclosed `\u{...` escapes.
  - Fixed `unescape_str` and `decode_string_mapped` accepting `\u{+41}` and `>6` hex digits.
- **Codec & `serde` correctness (`fln`)**:
  - Fixed `DecodeError::combine` and `alt` clobbering inner errors/spans in `Option`, `Result`,
    `Set`, `Map`, `Uuid`, and `DateTime<Utc>` (`Ok "bad"`, `Uuid "bad"`, etc.).
  - Fixed silent tuple/array/tuple-struct/`Span` truncation in `fln::serde` and `fln-ast`
    (`(1, 2, 3)` is now rejected for `(i32, i32)` and `Span`).
  - Fixed `f32` decoding silently saturating to `f32::INFINITY` on overflow (`1e308`).
  - Fixed `deserialize_con_any` handling of `Set [...]`, enum variant named `Map` colliding with
    `Map [(k, v)]`, and non-deterministic `HashMap` fallback ordering in `serde::ser`.
  - Fixed `RecordDecoder`/`SpannedRecordDecoder` alias collision marking all matching aliases seen
    so 3+ alias duplicates never also report spurious unknown-field errors.
- **Macro codegen & quasiquote fixes (`fln-macros`)**:
  - Fixed `#[fln(flatten)]` with `Option<T>`, multiple flattened fields, and `deny_unknown_fields`.
  - Fixed `unused_mut` warnings on empty/all-skipped structs, binding collisions with `__fields`
    and `skip_if` functions in enum struct variants, missing `Default` bounds on generic
    `default`/`skip` fields, duplicate attribute rejection, `transparent` active-field validation,
    raw-identifier (`r#`) stripping, and `to_snake_case`/`to_camel_case` edge cases.
  - Fixed trailing `//` comments in `fln_list!`, `fln_tuple!`, and `fln_record!`, multi-line
    `fln_record!("a = 1\nb = 2")` offside alignment, runtime `.expect` on large `BigInt`s, and
    trailing commas in `from_fln!`.

## [0.3.0] - 2026-12-19

### Breaking Changes

- **`fln-ast` (`SpannedValueKind`)**:
  - `SpannedValueKind::Int`, `SpannedValueKind::BigInt`, and `SpannedValueKind::Float` now carry
    `raw: Option<String>` preserving non-canonical numeric literal spellings (`0xFF`, `0o755`,
    `0b1010_0101`, `1_000_000`, `1.5e-3`, `0.1f32`, `10_000n`, `-0`, `-0n`).
  - `SpannedValueKind::String` is now a struct variant `{ value: String, style: StringStyle, raw:
    Option<String> }` preserving `"..."`, `r#"..."#`, and dedented `"""..."""` string literal
    styles.
  - Added convenience constructors on `SpannedValueKind` (`int`, `int_with_suffix`, `bigint`,
    `float`, `string`, `raw_string`, `multiline_string`) and re-exported `NumSuffix` and
    `StringStyle` from `fln-ast` and `fln`.

### Added

- **Literal-style preservation across spanned printing and formatting (`fln-ast`)**:
  - `pretty_spanned_text*`, `render_spanned_text`, and `format_text*` now preserve raw strings
    (single- and multi-line), re-indented dedented `"""..."""` strings, non-decimal integers,
    digit separators, and scientific/`f32` float literals.
- **`FromStr` for AST values (`fln-ast`)**: implemented `std::str::FromStr` for `Value` and
  `SpannedValue`.
- **Multi-error decoding (`fln`, `fln-macros`)**:
  - Added defaulted `FromFln::parse_fln_all` and `FromSpannedFln::parse_spanned_fln_all` returning
    `Result<Self, DecodeErrors>`, top-level `from_fln_all`, `decode_text_all`,
    `decode_text_all_with_limits`, `from_spanned_fln_all`, `from_unspanned_all`,
    `decode_spanned_all`, `decode_spanned_all_with_limits`, and `Errors`.
  - Added `RecordDecoder::unknown_field_errors`, `RecordDecoder::finish_all`, alias-aware field
    decoders on `RecordDecoder` / `SpannedRecordDecoder`, and path/span helpers on `DecodeErrors`.
  - `#[derive(FromFln)]` and `#[derive(FromSpannedFln)]` now generate full `parse_*_all`
    implementations collecting missing fields, invalid values, flattened errors, and unknown fields
    in one pass.
- **Derive macro attributes and generic support (`fln-macros`)**:
  - Automatic `ToFln` / `FromFln` / `FromSpannedFln` `where`-clause bounds for generic type
    parameters referenced by active fields.
  - New `#[fln(...)]` attributes: `skip`, `transparent`, `with = "mod_path"`, repeatable
    `alias = "..."` (fields and enum variants), and `crate = "path::to::fln"`.
- **Codec parity (`fln`)**:
  - Added fallible `try_encode_text` and `try_encode_pretty` accepting `RenderMode`.
  - Added `ToFln`, `FromFln`, and `FromSpannedFln` for `u128`, `isize`, `usize`, and tuples up to
    arity 12.
- **Fuzzing and formatter benchmarks**:
  - Added `cargo-fuzz` harness in `fuzz/` (`parse_recover`, `format_roundtrip`, `literals`) and
    `just fuzz-check` / `just fuzz` recipes.
  - Added `fln_format_text` and `fln_format_commented` benchmarks to `crates/fln-ast/benches/parse.rs`.

### Fixed

- **`validate_renderable` / `validate_spanned_renderable` (`fln-ast`)**: now reject empty
  `Tuple(vec![])` (`RenderError::EmptyTuple`), incompatible or out-of-range numeric suffixes
  (`RenderError::InvalidNumberSuffix`), and invalid/mismatched preserved `raw` literals
  (`RenderError::InvalidRawLiteral`).
- **Fuzz-discovered edge cases (`fln-literals`, `fln-ast`)**:
  - `decode_float` in `fln-ast` now rejects overflowing float literals (`1e9999`, `1e50f32`)
    instead of producing non-finite `f64::INFINITY`.
  - `format_text` and `pretty_spanned_text` handle `\r\r\n` inside line/block comments,
    multi-line strings, and raw strings while staying AST-preserving and idempotent.
  - `scan_string_recover`, `scan_raw_string_recover`, and `scan_string_continuation_recover`
    advance by a full UTF-8 scalar when invoked on a non-delimiter multi-byte character.
  - `decode_string` and `decode_string_mapped` now agree on dangling `\` before `\n` in recovered
    multi-line strings.
- **Unspanned `FromFln` error paths (`fln`)**: `Option`, `Result`, `Vec`, `LinkedList`, `Set`,
  `Map`, and tuples now attach exact `PathSegment` trails matching `FromSpannedFln`.
- **`#[fln(module = "...")]` validation (`fln-macros`)**: using `module` on a named struct without
  `constructor = "..."` now emits a compile-time error instead of being silently ignored.
- **CI concurrency & crate metadata**: updated `.github/workflows/ci.yml` to cancel superseded runs
  per branch/PR and updated `fln-macros` package description to include derive macros.

## [0.2.0] - 2026-12-19

### Added

- **Flick character literals & numbered placeholders (`fln-literals`, `fln-ast`)**: added
  `char_literal_end`, `scan_char`, `scan_char_recover`, `decode_char`, `escape_char`,
  `write_escaped_char*`, and reserved Flick numbered placeholders (`_1`..`_255`) from identifiers
  and record fields.
- **Fallible render validation (`fln-ast`)**: `validate_renderable`, `validate_spanned_renderable`,
  `try_render_text`, `try_pretty_text`, and spanned siblings validate record field names, duplicate
  spanned record fields, and constructor/module segment names.
- **Configurable parser limits (`fln-ast`, `fln`)**: added `ParseLimits` (`max_depth`, `max_nodes`,
  `max_collection_len`, `max_input_size`) and `*_with_limits` entry points across parser, codecs,
  and serde.
- **Comment-preserving formatter (`fln-ast`, `fln`)**: added `format_text`,
  `format_text_with_options`, `format_text_with_limits`, `collect_comments`, `contains_comments`,
  and `Comment`.

## [0.1.1] - 2026-11-26

### Changed

- Sped up literal scanning, decoding, and FLN parsing across `fln-literals` and `fln-ast`.
- Added parsing and literal scanning benchmarks (`just bench`).

## [0.1.0] - 2026-11-26

### Added

- Initial release of `fln-literals`, `fln-ast`, `fln-macros`, and `fln`: Flick-compatible literal
  scanners/decoders, layout-aware recovering parser, Wadler-Lindig pretty printer, typed and spanned
  codecs, optional `serde` integration, compile-time literal & derive proc-macros, and base-functor
  recursion schemes.

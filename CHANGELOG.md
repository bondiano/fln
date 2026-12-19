# Changelog

All notable changes to `fln` (`fln`, `fln-ast`, `fln-literals`, `fln-macros`) are documented in
this file.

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

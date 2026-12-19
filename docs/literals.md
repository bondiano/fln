# Flick-Compatible Literals (`fln-literals`)

`fln-literals` is a `#![no_std]` + `alloc` zero-dependency crate implementing the exact lexical
rules for Flick numbers, strings, character literals, comments, and reserved keywords. It powers
`fln-ast` and is structured so `flick-syntax`, `flick-plugin`, `flick-backend-support`, and
`flick-core` can depend on it directly without coupling to `fln`'s AST or codecs.

## Modules

- **`numbers`**: `scan_number` and error-recovering `scan_number_recover` validate decimal, `0x`,
  `0o`, and `0b` numbers, `_` separators, typed suffixes (`i8`..`u64`, `f32`), and `BigInt` (`n`).
  Rejects empty or non-digit starts (`NumberErrorKind::MissingDigits`), `.5`, `5.`, and leading
  decimal zeros (including `010n` as `InvalidBigInt`) while stopping before `..` range tokens and
  preserving `NumberKind` on malformed tokens. Exposes `is_integer_literal`, `number_value`,
  `float32_value`, `integer_value`, `unsigned_integer_value`, `bigint_digits`,
  `bigint_digits_value`, `bigint_signed_digits_value`, `bigint_value`, and arbitrary-width
  `bigint_to_decimal`.
- **`strings`**: `scan_string`, `scan_raw_string`, `scan_string_continuation`, and their
  error-recovering `*_recover` variants support single-line `"..."`, raw `r#"..."#`, and
  multi-line `"""..."""` strings with multi-error reporting and single-token recovery.
  `InterpolationMode` selects whether `\{` is reported as an error or returned as
  `StringScanOutcome::Hole`. Exposes `decode_string`, offset-mapped `decode_string_mapped`
  (`DecodedStringMap` / `DecodedUnit`), `unescape_str` (matching the scanner's strict 1–6 ASCII
  hex-digit `\u{...}` rule), `decode_string_part`, `escape_string`, `write_escaped_string`, and
  `write_escaped_string_with_case` (`EscapeHexCase`).
- **`chars`**: `char_literal_end`, `scan_char`, `scan_char_recover`, `decode_char`, `escape_char`,
  `write_escaped_char`, and `write_escaped_char_with_case` handle single-line Flick character
  literals (`'a'`, `'"'`, `'\''`, `'\n'`, `'\u{...}'`) while distinguishing them from loop labels
  (`'outer`), stopping at closing `'` on unclosed `\u{...` escapes, and forbidding multi-line
  `\u{...}` escapes.
- **`comments`**: `scan_line_comment` (`//` vs `///`), `scan_block_comment`, and
  `scan_block_comment_recover` (nested `/* ... */`).
- **`keywords`**: typed `Keyword` enum (`Keyword::ALL`, `Keyword::parse`, `is_record_label`,
  `is_parser_record_label`, `is_debug_label`), `RESERVED_KEYWORDS` (sorted Flick keyword table),
  `is_reserved_keyword`, `is_record_label_keyword` (`orelse`, `catch`, `echo`, `todo`), numbered
  placeholder helpers (`MAX_PLACEHOLDER_INDEX`, `placeholder_digits`, `placeholder_index`,
  `is_numbered_placeholder`), and validators `is_valid_ident`, `is_valid_con`,
  `is_valid_module_name`, and `is_valid_record_field` (rejecting numbered placeholders `_1`,
  `_01`, `_256`, ...).

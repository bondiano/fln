# fln

FLN (Flick Notation): a strict data subset of the [Flick](https://github.com/bondiano/flick-lang)
programming language with parsing, formatting, typed encoding/decoding, compile-time literals,
recursion schemes, and a standalone CLI for Rust.

## Features

- **`#![no_std]` + `alloc` Flick literal scanner & decoder (`fln-literals`)**: zero-dependency
  Flick numbers (`_`, `0x`, `0o`, `0b`, `i8`..`u64`, `f32`, `BigInt` `n`), strings (`"..."`,
  `r#"..."#`, dedented `"""..."""`, escapes, `\{...}` interpolation stop-points, and byte-offset
  maps via `decode_string_mapped`), character literals (`'a'`, `'\n'`, `'\u{...}'`), `//` / `///` /
  nested `/* ... */` comments, error-recovering scanners (`scan_*_recover`), and Flick `Keyword`,
  numbered placeholder (`_1`..`_255`), and module-name validators. Designed to be shared directly
  with `flick-syntax`.
- **`#![no_std]` + `alloc` layout-aware AST, diagnostics, and comment-preserving formatter (`fln-ast`)**:
  strict Flick expression subset covering unit `()`, booleans, signed integers, arbitrary-precision
  `BigInt`, ordered `Float` (with `Float::try_new`), character literals `'a'` (`Value::Char`),
  strings, 1- and N-tuples `(a,)` / `(a, b)`, lists `[a, b]`, layout-aligned or `;`-separated
  records `{ f = v; ... }`, and qualified ADT constructors `Mod.Con arg1 arg2`. Includes
  source-preserving `SpannedValue` / `parse_spanned_recover`, `LineIndex` and rustc-style caret
  diagnostic rendering (`render_diagnostic`, `ParseError::render`), value accessors (`as_*`,
  `get`), iterative `Drop` for deep trees, configurable `ParseLimits`, `RenderMode::StrictFlick`
  validation, Wadler-Lindig pretty-printing with `LayoutOptions::flick()` and
  `pretty_*_with_header`, and comment- and literal-style-preserving `format_text` /
  `pretty_spanned_text` (`"""..."""`, `r#"..."#`, `0xFF`, `1_000`, `1.5e-3`, `'\u{...}'`), plus
  `collect_comments` / `contains_comments`.
- **Typed & spanned codecs (`ToFln` / `FromFln` / `FromSpannedFln`)**: ergonomic `Result`-based
  combinators (`with_constructor`, `with_qualified_constructor`, `with_record`, `RecordDecoder`,
  `SpannedRecordDecoder`, `field_get`, `arg_get`, `alt`, etc.), fallible `try_encode_text` /
  `try_encode_pretty`, native ML `Option` (`None` / `Some x`), `Result` (`Ok x` / `Err e`),
  `u128`/`isize`/`usize`, `Box`/`Arc`/`Rc`/`Cow`/`[T; N]`/`VecDeque`/`NonZero*`/`IpAddr`/
  `SocketAddr`/`Float`/`Span`/`Spanned<T>` parity, tuples up to arity 12, composable
  `FlattenToFln`/`FlattenFromFln`/`FlattenFromSpannedFln` traits, path/span-enriched `DecodeError`
  with `.render(name, src)` snippet formatting, and full multi-error accumulation via `parse_*_all`
  / `decode_*_all` (`DecodeErrors` / `Errors`).
- **Compile-time literals and derives (`fln::qq`, `#[derive(ToFln, FromFln, FromSpannedFln)]`)**:
  proc-macros (`fln!`, `fln_list!`, `fln_tuple!`, `fln_record!`, `from_fln!`) that validate FLN
  syntax at compile time and emit direct AST constructors, plus generic-aware derive macros for
  structs and enums with `#[fln(...)]` attributes (`deny_unknown_fields`, `constructor`, `module`,
  `rename_all`, `transparent`, `crate`, `rename`, `alias`, `default`, `skip`, `skip_if`, `flatten`
  including `Option<T>` and multiple flattened structs, `with`) and automatic multi-error
  `parse_*_all` generation.
- **Recursion schemes (`fln::functor`)**: non-recursive base functors `ValueF<R>` and
  `SpannedValueF<R>` with `project`, `project_ref`, `embed`, `cata`, `try_cata`, `cata_owned`,
  `try_cata_owned`, `para`, `try_para`, `ana`, `try_ana`, `hylo`, `try_hylo`, and spanned
  counterparts (`cata_spanned`, `try_cata_spanned`, `para_spanned`, `try_para_spanned`).
- **Standalone CLI (`fln-cli`)**: `fln fmt [--check] [--stdout] [--flick] [--width N]`,
  `fln check [--strict-flick]`, `fln to-json [--compact]`, and
  `fln from-json [--compact] [--flick] [--width N] [--strict-flick]`.
- **Safe by construction**: `#![forbid(unsafe_code)]` across the entire workspace; all public
  types are `Send + Sync + 'static`.

## Installation

Add `fln` to your `Cargo.toml`:

```toml
[dependencies]
fln = "0.4"
```

Install the `fln` CLI tool:

```sh
cargo install fln-cli
```

### Cargo Features

All features are additive (`macros`, `uuid`, and `chrono` are enabled by default; `serde` is opt-in):

| Feature | Default | Capability |
| --- | --- | --- |
| `macros` | yes | Compile-time FLN literal macros in `fln::qq` and `#[derive(ToFln, FromFln, FromSpannedFln)]` |
| `uuid` | yes | `ToFln` / `FromFln` / `FromSpannedFln` for `uuid::Uuid` (`Uuid "..."`) |
| `chrono` | yes | `ToFln` / `FromFln` / `FromSpannedFln` for `chrono::DateTime<chrono::Utc>` (`Instant "..."`) |
| `serde` | no | `fln::serde` serializer/deserializer (with zero-copy `&str` and `Spanned<T>` support) and `Serialize`/`Deserialize` on `fln-ast` types |

For the core literals, AST, parser, printer, codecs, and recursion schemes with no optional
dependencies:

```toml
[dependencies]
fln = { version = "0.4", default-features = false }
```

For `#![no_std]` + `alloc` environments, depend directly on `fln-literals` or `fln-ast` with
`default-features = false`:

```toml
[dependencies]
fln-ast = { version = "0.4", default-features = false }
```

## Quick Start

### Parse, render, and pretty-print AST

```rust
use fln::{parse_text, pretty_text, render_text};

fn main() -> Result<(), fln::Error> {
    let ast = parse_text(
        "config.fln",
        r#"
App.Config {
  port = 8080
  hosts = ["a", "b"]
}
"#,
    )?;
    assert_eq!(
        render_text(&ast),
        r#"App.Config { hosts = ["a", "b"]; port = 8080 }"#,
    );
    let _formatted = pretty_text(&ast);
    Ok(())
}
```

### Custom typed encoding and decoding

```rust
use fln::{
    DecodeResult, FromFln, ToFln, Value, arg_get, decode_text, encode_text, field_get, mk_record,
    with_qualified_constructor, with_record,
};

#[derive(Debug, PartialEq, Eq)]
struct Person {
    first: String,
    last: String,
}

impl ToFln for Person {
    fn to_fln(&self) -> Value {
        Value::qualified_constructor(
            ["App"],
            "Person",
            [mk_record([
                ("first", self.first.to_fln()),
                ("last", self.last.to_fln()),
            ])],
        )
    }
}

impl FromFln for Person {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        with_qualified_constructor(&["App"], "Person", value, |args| {
            let body: Value = arg_get(0, args)?;
            with_record(&body, |rec| {
                Ok(Self {
                    first: field_get("first", rec)?,
                    last: field_get("last", rec)?,
                })
            })
        })
    }
}

fn main() -> Result<(), fln::Error> {
    let fred = Person {
        first: "Fred".into(),
        last: "Mertz".into(),
    };
    let text = encode_text(&fred);
    assert_eq!(text, r#"App.Person { first = "Fred"; last = "Mertz" }"#);

    let decoded: Person = decode_text("person.fln", &text)?;
    assert_eq!(decoded, fred);
    Ok(())
}
```

### Compile-time FLN literals (`macros` feature)

```rust
use fln::qq::{fln, fln_record, from_fln};
use fln::{Value, render_text};

let tagged = fln!("App.Flag true");
assert_eq!(
    tagged,
    Value::qualified_constructor(["App"], "Flag", [Value::Bool(true)]),
);

let rec = fln_record!(r#"
    host = "localhost"
    port = 8080
"#);
assert_eq!(render_text(&rec), r#"{ host = "localhost"; port = 8080 }"#);

let pair: (bool, Option<i64>) = from_fln!("(true, Some 42)")?;
assert_eq!(pair, (true, Some(42)));
```

Invalid FLN syntax inside `fln!`, `fln_list!`, `fln_tuple!`, `fln_record!`, or `from_fln!` fails
compilation with the parser's diagnostic.

## Documentation

Guides:

- [Flick-Compatible Literals (`fln-literals`)](https://github.com/bondiano/fln/blob/main/docs/literals.md):
  zero-dependency `#![no_std]` scanners and decoders shared with Flick.
- [AST, Parsing, Diagnostics, and Pretty-Printing](https://github.com/bondiano/fln/blob/main/docs/ast.md):
  data model, strict Flick subset grammar, `LineIndex` diagnostics, layout rules, ordering
  guarantees, and Wadler-Lindig layout options.
- [Encoding and Decoding (`ToFln` / `FromFln` / `FromSpannedFln`)](https://github.com/bondiano/fln/blob/main/docs/codecs.md):
  built-in type mappings, flatten traits, strict record decoders, spanned decoding, combinators,
  `serde` integration, and path/span diagnostics.
- [Compile-Time Macros and Derives (`fln::qq`, `#[derive(...)]`)](https://github.com/bondiano/fln/blob/main/docs/macros.md):
  literal macros, compile-time validation, `from_fln!`, and
  `#[derive(ToFln, FromFln, FromSpannedFln)]`.
- [Base Functors and Recursion Schemes (`fln::functor`)](https://github.com/bondiano/fln/blob/main/docs/functor.md):
  `ValueF<R>`, `SpannedValueF<R>`, `project`/`embed`, and infallible/fallible recursion schemes.

Build local API reference docs with:

```sh
just doc
```

## Workspace Layout

| Crate | Purpose |
| --- | --- |
| [`crates/fln`](https://github.com/bondiano/fln/tree/main/crates/fln) | Main user-facing crate: re-exports literals, AST, and macros, adds codecs, `serde`, and recursion schemes |
| [`crates/fln-literals`](https://github.com/bondiano/fln/tree/main/crates/fln-literals) | `#![no_std]` + `alloc` zero-dependency Flick-compatible number, string, char, comment, and keyword scanner/decoder |
| [`crates/fln-ast`](https://github.com/bondiano/fln/tree/main/crates/fln-ast) | `#![no_std]` + `alloc` AST types (`Value`, `SpannedValue`, `Span`, `LineIndex`, `Constructor`, `BigInt`, `Float`), layout-aware & recovering parser, diagnostic renderer, and Wadler-Lindig printer |
| [`crates/fln-macros`](https://github.com/bondiano/fln/tree/main/crates/fln-macros) | Proc-macro crate providing compile-time FLN literal macros and `ToFln` / `FromFln` / `FromSpannedFln` derives |
| [`crates/fln-cli`](https://github.com/bondiano/fln/tree/main/crates/fln-cli) | `fln` command-line formatter, syntax/strict-Flick validator, and JSON converter |

## Development

Requires Rust `1.95.0` (pinned in
[rust-toolchain.toml](https://github.com/bondiano/fln/blob/main/rust-toolchain.toml)),
[`just`](https://just.systems/),
[`cargo-machete`](https://github.com/bnjbvr/cargo-machete), and Node.js (for
[tools/style/no-iife.mjs](https://github.com/bondiano/fln/blob/main/tools/style/no-iife.mjs)).

```sh
just fmt           # format workspace with rustfmt.toml
just lint          # fmt --check, clippy -D warnings (all targets + isolated features), cargo machete, no-iife
just no-std        # verify #![no_std] + alloc builds of fln-literals and fln-ast
just test          # workspace unit/property/UI/doc tests + isolated feature matrix
just doc           # build rustdoc with -D warnings
just wasm          # check wasm32-unknown-unknown and wasm32-wasip2 builds
just package-check # inspect packaged file lists for all 5 crates
just bench         # run fln-literals and fln-ast parsing/formatting benchmarks
just fuzz-check    # verify cargo-fuzz targets compile on nightly
just fuzz format_roundtrip 30  # run a cargo-fuzz target for 30s
just check         # full CI gate: lint + no-std + test + doc
```

## License

MIT.

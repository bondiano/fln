# Compile-Time Literals and Derive Macros (`fln::qq` & `#[derive]`)

When the `macros` Cargo feature is enabled (on by default), `fln` exports five compile-time
literal macros in `fln::qq` and three derive macros (`ToFln`, `FromFln`, `FromSpannedFln`) at the
crate root.

## Literal Macros (`fln::qq`)

| Macro | Input | Output type |
| --- | --- | --- |
| `fln!("...")` | Any single FLN value | `fln::Value` |
| `fln_list!("...")` | Comma-separated elements (without outer `[` `]`) | `fln::Value` (`Value::List`) |
| `fln_tuple!("...")` | 1-tuple `x,` or 2+ comma-separated elements (without outer `(` `)`) | `fln::Value` (`Value::Tuple`) |
| `fln_record!("...")` | `;`-separated or layout-aligned fields (without outer `{` `}`) | `fln::Value` (`Value::Record`) |
| `from_fln!("...")` / `from_fln!(T, "...")` | Any single FLN value (+ optional target type) | `fln::DecodeResult<T>` |

## Derive Macros

- `#[derive(ToFln)]`: emits `Value::Record` for named structs (or `Value::Constructor` when
  annotated with `#[fln(constructor = "...")]`), and `Value::Constructor` for tuple structs, unit
  structs, and enums.
- `#[derive(FromFln)]`: generates `FromFln` using `RecordDecoder` and constructor matching.
- `#[derive(FromSpannedFln)]`: generates `FromSpannedFln` using `SpannedRecordDecoder`, allowing
  fields of type `fln::Spanned<T>` and reporting exact key/value spans on errors.

Supported `#[fln(...)]` attributes:

- Container: `deny_unknown_fields`, `constructor = "Name"`, `module = "App.Config"`,
  `rename_all = "snake_case" | "camelCase" | "PascalCase"`.
- Field: `rename = "name"`, `default`, `default = "path::to::fn"`, `skip_if = "path::to::pred"`
  (alias `skip_serializing_if = "path::to::pred"`), `flatten` (merges nested records or
  string-keyed maps into the enclosing record; put `deny_unknown_fields` on the flattened struct
  rather than the outer container).
- Variant: `rename = "ConName"`.

## Examples

```rust
use fln::qq::{fln, fln_list, fln_record, fln_tuple, from_fln};
use fln::{FromSpannedFln, Spanned, decode_spanned, render_text};

let user = fln!(r#"App.User { name = "Ada"; age = 30 }"#);
assert_eq!(render_text(&user), r#"App.User { age = 30; name = "Ada" }"#);

let list = fln_list!("1, 2, 3,");
let single = fln_tuple!("42,");
let rec = fln_record!(r#"
    host = "localhost"
    port = 8080
"#);

let explicit = from_fln!((bool, i64), "(true, 42)")?;
let inferred: (bool, i64) = from_fln!("(true, 42)")?;
assert_eq!(explicit, inferred);

#[derive(FromSpannedFln)]
#[fln(deny_unknown_fields)]
struct Host {
    name: Spanned<String>,
}
let host: Host = decode_spanned("host.fln", r#"{ name = "edge" }"#)?;
assert_eq!(host.name.get_ref(), "edge");
```

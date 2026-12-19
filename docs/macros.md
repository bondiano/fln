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
  annotated with `#[fln(constructor = "...")]`), `Value::Constructor` for tuple structs, unit
  structs, and enums, or delegates directly to the single active field for `#[fln(transparent)]`.
- `#[derive(FromFln)]`: generates both fail-fast `parse_fln` and multi-error `parse_fln_all`
  (`DecodeErrors`) using `RecordDecoder` and direct constructor dispatch.
- `#[derive(FromSpannedFln)]`: generates both `parse_spanned_fln` and `parse_spanned_fln_all`
  using `SpannedRecordDecoder`, allowing `fln::Spanned<T>` fields and reporting exact key/value
  spans on errors.
- **Generics**: all three derives automatically add `ToFln` / `FromFln` / `FromSpannedFln` `where`
  bounds for generic type parameters used by active (non-`skip`, non-`with`) fields.

Supported `#[fln(...)]` attributes:

- Container:
  - `deny_unknown_fields`
  - `constructor = "Name"` (structs only)
  - `module = "App.Config"` (enums, unit/tuple structs, and named structs with `constructor = "..."`)
  - `rename_all = "snake_case" | "camelCase" | "PascalCase"`
  - `transparent` (structs with exactly 1 non-skipped field; delegates directly without a record or
    constructor wrapper)
  - `crate = "path::to::fln"` (overrides the `::fln` path in generated impls)
- Field:
  - `rename = "name"`
  - `alias = "old_name"` (repeatable; accepted on decode, not emitted on encode)
  - `default`, `default = "path::to::fn"`
  - `skip` (omitted on encode; initialized with `Default::default()` or `default = "..."` on decode)
  - `skip_if = "path::to::pred"` (alias `skip_serializing_if = "path::to::pred"`)
  - `with = "mod_path"` (delegates encoding/decoding to `mod_path::to_fln`, `mod_path::parse_fln`,
    and `mod_path::parse_spanned_fln`)
  - `flatten` (merges nested records or string-keyed maps into the enclosing record; put
    `deny_unknown_fields` on the flattened struct rather than the outer container)
- Variant:
  - `rename = "ConName"`
  - `alias = "OldConName"` (repeatable; accepted on decode, not emitted on encode)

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

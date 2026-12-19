# Base Functors and Recursion Schemes (`fln::functor`)

`fln::functor` factors recursive child positions out of `Value` and `SpannedValue` via the
non-recursive base functors `ValueF<R>` and `SpannedValueF<R>`, letting you write generic folds,
unfolds, and AST transformations without manual recursion boilerplate.

## Types and Single-Layer Conversions

- `ValueF<R>`: mirrors all 11 `Value` variants (including `Char(char)`), with recursive child slots
  parameterized by `R` (`Tuple(Vec<R>)`, `List(Vec<R>)`, `Record(Vec<(String, R)>)`,
  `Constructor { path, name, args: Vec<R> }`).
- `ValueF::map(self, f)` maps over every direct child position; `ValueF::try_map(self, f)` maps
  fallibly with short-circuiting `Result`.
- `project(Value) -> ValueF<Value>` unwraps one layer by value.
- `project_ref(&Value) -> ValueF<&Value>` unwraps one layer by reference without cloning nested
  children.
- `embed(ValueF<Value>) -> Value` re-wraps one layer into a `Value`.
- `SpannedValueF<R>` (`{ span: Span, kind: SpannedValueKindF<R> }`) and `SpannedFieldF<R>`:
  mirror `SpannedValue` while preserving every source `Span`, numeric suffix, string style, and
  raw literal spelling. Convert one layer with `project_spanned_ref(&SpannedValue)` and map with
  `SpannedValueF::map` / `SpannedValueF::try_map`.

## Schemes

| Function | Direction | Signature summary |
| --- | --- | --- |
| `cata` / `try_cata` | bottom-up fold (borrowed) | `(&Value, &mut FnMut(ValueF<A>) -> A / Result<A, E>)` |
| `cata_owned` / `try_cata_owned` | bottom-up fold (owning) | `(Value, &mut FnMut(ValueF<A>) -> A / Result<A, E>)` |
| `para` / `try_para` | bottom-up fold with original subtrees | `(&'a Value, &mut FnMut(ValueF<(&'a Value, A)>) -> A / Result<A, E>)` |
| `ana` / `try_ana` | top-down unfold | `(S, &mut FnMut(S) -> ValueF<S> / Result<ValueF<S>, E>)` |
| `hylo` / `try_hylo` | fused unfold then fold (no intermediate AST) | `(S, coalg, alg)` |
| `cata_spanned` / `try_cata_spanned` | spanned bottom-up fold | `(&SpannedValue, &mut FnMut(SpannedValueF<A>) -> A / Result<A, E>)` |
| `para_spanned` / `try_para_spanned` | spanned bottom-up paramorphism | `(&'a SpannedValue, &mut FnMut(SpannedValueF<(&'a SpannedValue, A)>) -> A / Result<A, E>)` |

## Example

```rust
use fln::functor::{ValueF, try_cata};
use fln::parse_text;

let ast = parse_text("nums", "Box (1, [2, 3], { a = 4 })")?;
let total: Result<i128, &'static str> = try_cata(&ast, &mut |layer| match layer {
    ValueF::Int(n) if n < 0 => Err("negative integer"),
    ValueF::Int(n) => Ok(n),
    ValueF::Tuple(xs) | ValueF::List(xs) | ValueF::Constructor { args: xs, .. } => {
        Ok(xs.into_iter().sum())
    }
    ValueF::Record(fields) => Ok(fields.into_iter().map(|(_, v)| v).sum()),
    _ => Ok(0),
});
assert_eq!(total, Ok(10));
```

# Base Functor and Recursion Schemes (`fln::functor`)

`fln::functor` factors recursive child positions out of `Value` via the non-recursive base functor
`ValueF<R>`, letting you write generic folds, unfolds, and AST transformations without manual
recursion boilerplate.

## Types and Single-Layer Conversions

- `ValueF<R>`: mirrors all 10 `Value` variants, with recursive child slots parameterized by `R`
  (`Tuple(Vec<R>)`, `List(Vec<R>)`, `Record(Vec<(String, R)>)`, `Constructor { path, name, args:
  Vec<R> }`).
- `ValueF::map(self, f)` maps over every direct child position; `ValueF::try_map(self, f)` maps
  fallibly with short-circuiting `Result`.
- `project(Value) -> ValueF<Value>` unwraps one layer by value.
- `project_ref(&Value) -> ValueF<&Value>` unwraps one layer by reference without cloning nested
  children.
- `embed(ValueF<Value>) -> Value` re-wraps one layer into a `Value`.

## Schemes

| Function | Direction | Signature summary |
| --- | --- | --- |
| `cata` | bottom-up fold (borrowed) | `(&Value, &mut FnMut(ValueF<A>) -> A) -> A` |
| `cata_owned` | bottom-up fold (owning) | `(Value, &mut FnMut(ValueF<A>) -> A) -> A` |
| `para` | bottom-up fold with original subtrees | `(&'a Value, &mut FnMut(ValueF<(&'a Value, A)>) -> A) -> A` |
| `ana` | top-down unfold | `(S, &mut FnMut(S) -> ValueF<S>) -> Value` |
| `hylo` | fused unfold then fold (no intermediate AST) | `(S, coalg, alg) -> A` |

## Example

```rust
use fln::functor::{ValueF, cata};
use fln::parse_text;

let ast = parse_text("nums", "Box (1, [2, 3], { a = 4 })")?;
let total: i128 = cata(&ast, &mut |layer| match layer {
    ValueF::Int(n) => n,
    ValueF::Tuple(xs) | ValueF::List(xs) | ValueF::Constructor { args: xs, .. } => {
        xs.into_iter().sum()
    }
    ValueF::Record(fields) => fields.into_iter().map(|(_, v)| v).sum(),
    _ => 0,
});
assert_eq!(total, 10);
```

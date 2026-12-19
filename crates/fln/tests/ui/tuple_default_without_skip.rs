#[derive(fln::FromFln)]
struct TupleDefaultNoSkip(#[fln(default)] i32);

fn main() {}

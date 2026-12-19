#[derive(fln::ToFln, fln::FromFln)]
struct FlattenNonRecord {
    #[fln(flatten)]
    bad: i32,
}

fn main() {}

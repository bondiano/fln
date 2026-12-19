#[derive(fln::ToFln)]
#[fln(transparent)]
struct TransparentFieldAttr {
    #[fln(rename = "renamed")]
    inner: i32,
}

fn main() {}

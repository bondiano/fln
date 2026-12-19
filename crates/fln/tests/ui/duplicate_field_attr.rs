#[derive(fln::FromFln)]
struct DupFieldAttr {
    #[fln(rename = "a", rename = "b")]
    x: i32,
}

fn main() {}

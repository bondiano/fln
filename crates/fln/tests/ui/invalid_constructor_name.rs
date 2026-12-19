#[derive(fln::ToFln)]
#[fln(constructor = "lowercase")]
struct InvalidCon {
    x: i32,
}

fn main() {}

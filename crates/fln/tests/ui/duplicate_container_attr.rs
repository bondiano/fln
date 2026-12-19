#[derive(fln::ToFln)]
#[fln(constructor = "A", constructor = "B")]
struct DupConstructor {
    x: i32,
}

fn main() {}

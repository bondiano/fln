#[derive(fln::FromFln)]
struct FlattenDefault {
    #[fln(flatten, default)]
    extra: std::collections::BTreeMap<String, String>,
}

fn main() {}

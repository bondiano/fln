#[derive(fln::FromFln)]
enum DupVariantAlias {
    #[fln(alias = "Beta")]
    Alpha,
    Beta,
}

fn main() {}

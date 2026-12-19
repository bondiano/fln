#[derive(fln::ToFln)]
struct InvalidFieldLabel {
    #[fln(rename = "schema-version")]
    schema_version: u32,
}

fn main() {}

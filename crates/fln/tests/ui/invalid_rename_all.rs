#[derive(fln::ToFln)]
#[fln(rename_all = "kebab-case")]
struct InvalidRenameAll {
    host_name: String,
}

fn main() {}

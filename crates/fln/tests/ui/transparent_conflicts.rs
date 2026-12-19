#[derive(fln::ToFln)]
#[fln(transparent, deny_unknown_fields)]
struct TransparentConflict(i32);

fn main() {}

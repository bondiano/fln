#[derive(fln::ToFln)]
#[fln(transparent)]
struct TransparentZeroActive {
    #[fln(skip)]
    a: i32,
}

fn main() {}

#![cfg(feature = "macros")]

#[test]
fn macro_ui_compile_fail() {
    let t = trybuild::TestCases::new();
    t.compile_fail("tests/ui/*.rs");
}

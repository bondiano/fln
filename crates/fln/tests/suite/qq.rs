use fln::qq::{fln, fln_list, fln_record, fln_tuple, from_fln};
use fln::{BigInt, Value, render_text};

#[test]
fn compile_time_literals_expand_to_ast() {
    let val = fln!(r#"App.User { name = "Ada"; offset = (-10); big = 42n }"#);
    assert_eq!(
        render_text(&val),
        r#"App.User { big = 42n; name = "Ada"; offset = -10 }"#,
    );

    let list = fln_list!("1, 2, 3,");
    assert_eq!(render_text(&list), "[1, 2, 3]");

    let tuple = fln_tuple!("true, Some (-5), 3.5");
    assert_eq!(render_text(&tuple), "(true, Some (-5), 3.5)");

    let single_tuple = fln_tuple!("42,");
    assert_eq!(render_text(&single_tuple), "(42,)");

    let record = fln_record!(
        r#"
        host = "localhost"
        port = 8080
    "#
    );
    assert_eq!(
        render_text(&record),
        r#"{ host = "localhost"; port = 8080 }"#
    );

    let big_ast = fln!("-1000000000000000000000000000000n");
    assert_eq!(
        big_ast,
        Value::BigInt(BigInt::parse("-1000000000000000000000000000000").expect("valid")),
    );
}

#[test]
fn from_fln_macro_decodes_explicit_and_inferred() {
    let explicit = from_fln!((bool, Option<i64>), "(true, Some 42)").expect("decodes");
    let inferred: (bool, Option<i64>) = from_fln!("(true, Some 42)").expect("decodes");
    assert_eq!(explicit, (true, Some(42)));
    assert_eq!(explicit, inferred);

    // Trailing comma is accepted in `from_fln!`.
    let trailing = from_fln!(i32, "42",).expect("decodes");
    assert_eq!(trailing, 42);
}

#[test]
fn qq_char_trailing_comments_and_multiline_record() {
    let ch = fln!(r"'\n'");
    assert_eq!(ch, Value::Char('\n'));

    // Trailing `//` comments inside body macros must not swallow the closing delimiter.
    let list = fln_list!("1, 2 // trailing comment");
    assert_eq!(render_text(&list), "[1, 2]");

    let tuple = fln_tuple!("true, 'a' // trailing comment");
    assert_eq!(render_text(&tuple), "(true, 'a')");

    // Multi-line `fln_record!` without a leading newline must preserve offside alignment.
    let rec = fln_record!("a = 1\nb = 2 // trailing comment");
    assert_eq!(render_text(&rec), "{ a = 1; b = 2 }");

    // Multi-line constructor applications inside `fln_list!` and `fln_tuple!` use bracket rules.
    let ml_list = fln_list!("\n  Some\n  42,\n  None\n");
    assert_eq!(render_text(&ml_list), "[Some 42, None]");

    let ml_tuple = fln_tuple!("\n  Some\n  42,\n  None\n");
    assert_eq!(render_text(&ml_tuple), "(Some 42, None)");

    // Column-0 elements on new lines still work inside `fln_list!` / `fln_tuple!`.
    let col0_list = fln_list!("1,\n2");
    assert_eq!(render_text(&col0_list), "[1, 2]");
}

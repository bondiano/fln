use std::collections::BTreeMap;
use std::fmt::Write as _;

use fln::literals::{CommentKind, NumSuffix, is_valid_con, is_valid_record_field};
use fln::{
    BigInt, Doc, FLICK_LINE_WIDTH, Float, LayoutOptions, LineCol, LineIndex, PageWidth,
    ParseLimits, Parser, RenderError, RenderMode, Span, Spanned, SpannedField, SpannedValue,
    SpannedValueKind, Value, collect_comments, contains_comments, decode_spanned_with_limits,
    decode_text_with_limits, format_text, format_text_with_limits, format_text_with_options,
    mk_list, mk_record, mk_tuple, parse_spanned, parse_spanned_recover,
    parse_spanned_recover_with_limits, parse_spanned_with_limits, parse_text,
    parse_text_with_limits, pretty_spanned_text, pretty_spanned_text_with_options,
    pretty_spanned_with_header, pretty_text, pretty_text_with_options, pretty_with_header,
    render_spanned_text, render_text, try_pretty_spanned_text, try_pretty_spanned_with_header,
    try_pretty_text, try_pretty_with_header, try_render_spanned_text, try_render_text,
    validate_spanned_renderable,
};
use proptest::prelude::*;

fn gen_ident_tail() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop::sample::select(
            "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_"
                .chars()
                .collect::<Vec<_>>(),
        ),
        0..=10,
    )
    .prop_map(|cs| cs.into_iter().collect())
}

fn gen_record_field() -> impl Strategy<Value = String> {
    let lower_first =
        prop::sample::select("abcdefghijklmnopqrstuvwxyz_".chars().collect::<Vec<_>>());
    let upper_first =
        prop::sample::select("ABCDEFGHIJKLMNOPQRSTUVWXYZ".chars().collect::<Vec<_>>());
    prop_oneof![
        8 => (lower_first, gen_ident_tail()).prop_map(|(f, t)| format!("{f}{t}")),
        2 => (upper_first, gen_ident_tail()).prop_map(|(f, t)| format!("{f}{t}")),
        1 => prop::sample::select(vec![
            "orelse".to_owned(),
            "catch".to_owned(),
            "echo".to_owned(),
            "todo".to_owned(),
        ]),
    ]
    .prop_filter("must be a valid Flick record field", |s| {
        is_valid_record_field(s)
    })
}

fn gen_con_name() -> impl Strategy<Value = String> {
    let upper_first =
        prop::sample::select("ABCDEFGHIJKLMNOPQRSTUVWXYZ".chars().collect::<Vec<_>>());
    (upper_first, gen_ident_tail())
        .prop_map(|(f, t)| format!("{f}{t}"))
        .prop_filter("must be a valid constructor", |s| is_valid_con(s))
}

fn gen_string_with_escapes() -> impl Strategy<Value = String> {
    let char_strat = prop_oneof![
        16 => any::<char>(),
        1 => prop::sample::select(vec!['\\', '\n', '\r', '\t', '"', '\0', '0', '5', '{']),
    ];
    prop::collection::vec(char_strat, 0..=16).prop_map(|cs| cs.into_iter().collect())
}

fn gen_finite_float() -> impl Strategy<Value = Value> {
    any::<f64>()
        .prop_filter("FLN only represents finite floats", |f| f.is_finite())
        .prop_map(Value::floating)
}

fn gen_bigint() -> impl Strategy<Value = Value> {
    (
        any::<bool>(),
        prop::collection::vec(
            prop::sample::select("0123456789".chars().collect::<Vec<_>>()),
            1..=45,
        ),
    )
        .prop_map(|(neg, digits)| {
            let raw: String = digits.into_iter().collect();
            let full = if neg {
                format!("-{raw}n")
            } else {
                format!("{raw}n")
            };
            Value::BigInt(BigInt::parse(&full).expect("valid generated BigInt"))
        })
}

fn gen_atomic_value() -> impl Strategy<Value = Value> {
    prop_oneof![
        Just(Value::Unit),
        any::<bool>().prop_map(Value::Bool),
        any::<char>().prop_map(Value::Char),
        any::<i128>().prop_map(Value::Int),
        gen_bigint(),
        gen_finite_float(),
        gen_string_with_escapes().prop_map(Value::String),
        gen_con_name().prop_map(Value::unit_constructor),
        (prop::collection::vec(gen_con_name(), 1..=3), gen_con_name())
            .prop_map(|(path, name)| Value::qualified_constructor(path, name, [])),
    ]
}

fn gen_value() -> BoxedStrategy<Value> {
    gen_atomic_value()
        .prop_recursive(3, 64, 6, |inner| {
            prop_oneof![
                prop::collection::vec(inner.clone(), 1..=5).prop_map(mk_tuple),
                prop::collection::vec(inner.clone(), 0..=6).prop_map(mk_list),
                prop::collection::vec((gen_record_field(), inner.clone()), 0..=6)
                    .prop_map(mk_record),
                (
                    prop::collection::vec(gen_con_name(), 0..=2),
                    gen_con_name(),
                    prop::collection::vec(inner, 0..=4),
                )
                    .prop_map(|(path, name, args)| Value::qualified_constructor(path, name, args)),
            ]
        })
        .boxed()
}

proptest! {
    #[test]
    fn prop_rendered_can_parse_back(val in gen_value()) {
        let rendered = render_text(&val);
        let reparsed = parse_text("<generated>", &rendered);
        prop_assert_eq!(reparsed, Ok(val), "rendered: {}", rendered);
    }

    #[test]
    fn prop_pretty_can_parse_back(val in gen_value()) {
        let pretty = pretty_text(&val);
        let reparsed = parse_text("<generated>", &pretty);
        prop_assert_eq!(reparsed, Ok(val), "pretty:\n{}", pretty);
    }

    #[test]
    fn prop_pretty_narrow_can_parse_back(val in gen_value()) {
        let opts = LayoutOptions {
            page_width: PageWidth::AvailablePerLine {
                line_width: 24,
                ribbon_fraction: 1.0,
            },
        };
        let pretty = pretty_text_with_options(&val, opts);
        let reparsed = parse_text("<generated>", &pretty);
        prop_assert_eq!(reparsed, Ok(val), "narrow pretty:\n{}", pretty);
    }
}

#[test]
fn empty_containers_and_unit() {
    assert_eq!(parse_text("t", "()"), Ok(Value::Unit));
    assert_eq!(parse_text("t", "[ ]"), Ok(Value::List(Vec::new())));
    assert_eq!(parse_text("t", "{ }"), Ok(Value::Record(BTreeMap::new())));
}

#[test]
fn flick_negative_arg_and_application_rules() {
    assert_eq!(
        parse_text("t", "Point (-1) (-2)"),
        Ok(Value::constructor(
            "Point",
            [Value::Int(-1), Value::Int(-2)]
        )),
    );
    assert_eq!(
        render_text(&Value::constructor(
            "Point",
            [Value::Int(-1), Value::Int(-2)]
        )),
        "Point (-1) (-2)",
    );
    assert!(parse_text("t", "Point -1").is_err());
    assert!(parse_text("t", "Big -10n").is_err());
    assert!(parse_text("t", "Real -1.5").is_err());

    // Bare negative values work directly outside constructor argument position.
    assert_eq!(parse_text("t", "-42"), Ok(Value::Int(-42)));
    assert_eq!(
        parse_text("t", "[-1, -2.5, -3n]"),
        Ok(mk_list([
            Value::Int(-1),
            Value::floating(-2.5),
            Value::bigint(-3_i32),
        ])),
    );

    // Juxtaposition vs parenthesized nested constructor.
    assert_eq!(
        parse_text("t", "Pair None 1"),
        Ok(Value::constructor(
            "Pair",
            [Value::unit_constructor("None"), Value::Int(1)],
        )),
    );
    assert_eq!(
        parse_text("t", "Some (Ok 1)"),
        Ok(Value::constructor(
            "Some",
            [Value::constructor("Ok", [Value::Int(1)])],
        )),
    );
    assert_eq!(
        render_text(&Value::constructor(
            "Some",
            [Value::constructor("Ok", [Value::Int(1)])],
        )),
        "Some (Ok 1)",
    );
}

#[test]
fn qualified_constructors_require_adjacent_uppercase_segments() {
    assert_eq!(
        parse_text("t", "App.Auth.User \"Ada\" 30"),
        Ok(Value::qualified_constructor(
            ["App", "Auth"],
            "User",
            [Value::string("Ada"), Value::Int(30)],
        )),
    );
    assert!(parse_text("t", "App . User").is_err());
    assert!(parse_text("t", "App.user").is_err());
}

#[test]
fn layout_records_and_indented_values() {
    let src = "\
{
  host = \"localhost\"
  port = 8080
  nested =
    {
      a = 1
      b = 2
    }
  user = User
    \"Ada\"
    {
      active = true
    }
  orelse = 1
  catch = 2
  echo = 3
  todo = 4
}";
    let parsed = parse_text("layout.fln", src).expect("valid layout record");
    let rendered = render_text(&parsed);
    assert_eq!(parse_text("reparse", &rendered), Ok(parsed.clone()));

    // Same-line opening brace style `{ a = 1\n  b = 2 }`.
    let inline_open = "{ a = 1\n  b = 2 }";
    assert_eq!(
        parse_text("inline", inline_open),
        Ok(mk_record([("a", Value::Int(1)), ("b", Value::Int(2))])),
    );

    // Semicolon separated with optional trailing semicolon.
    assert_eq!(
        parse_text("semi", "{ a = 1; b = 2; }"),
        Ok(mk_record([("a", Value::Int(1)), ("b", Value::Int(2))])),
    );

    // Unindented value on the next line must fail.
    let bad_indent = "{\n  a =\n  1\n}";
    assert!(parse_text("bad_indent", bad_indent).is_err());

    // Bracket dedent to column 0 or left of enclosing aligned block must fail (Flick rule).
    assert!(parse_text("bad_bracket_col0", "{\n  xs = [\n1,\n2\n  ]\n}").is_err());
    assert!(parse_text("bad_bracket_left", "{\n    xs = [\n  1,\n  2\n    ]\n}").is_err());
    // Dedented closing bracket remains valid.
    assert_eq!(
        parse_text("dedent_close", "{\n  xs = [\n    1,\n    2,\n]\n}"),
        Ok(mk_record([("xs", mk_list([Value::Int(1), Value::Int(2)]))])),
    );

    // Duplicate record field must fail.
    assert!(parse_text("dup", "{ a = 1; a = 2 }").is_err());

    // Reserved Flick keywords rejected as record fields.
    assert!(parse_text("kw_type", "{ type = 1 }").is_err());
    assert!(parse_text("kw_from", "{ from = \"a\" }").is_err());
    assert!(parse_text("kw_error", "{ error = false }").is_err());
    assert!(parse_text("kw_underscore", "{ _ = 1 }").is_err());

    // Flick numbered placeholders (`_1`, `_0`, `_01`, `_256`, ...) are never record fields,
    // while underscored names with letters remain valid.
    for bad in ["_0", "_01", "_1", "_255", "_256"] {
        let doc = format!("{{ {bad} = 1 }}");
        let err = parse_text("placeholder_field", &doc).expect_err("placeholder rejected");
        assert!(
            err.message().contains("numbered placeholder"),
            "unexpected error for {bad}: {err}"
        );
    }
    assert_eq!(
        parse_text("underscored_ok", "{ _1_value = 1; value_1 = 2; _priv = 3 }"),
        Ok(mk_record([
            ("_1_value", Value::Int(1)),
            ("value_1", Value::Int(2)),
            ("_priv", Value::Int(3)),
        ])),
    );
}

#[test]
fn tabs_rejected_outside_strings_and_comments() {
    assert!(parse_text("tab", "{\n\ta = 1\n}").is_err());
    // Tabs inside strings and comments remain legal.
    assert_eq!(
        parse_text("tab_ok", "//\tcomment\n\"a\tb\""),
        Ok(Value::string("a\tb")),
    );
}

#[test]
fn flick_numbers_strings_and_single_tuples() {
    assert_eq!(parse_text("hex", "0xFF_FF"), Ok(Value::Int(0xFFFF)));
    assert_eq!(parse_text("oct", "0o17"), Ok(Value::Int(15)));
    assert_eq!(
        parse_text("bin", "0b1010_0101"),
        Ok(Value::Int(0b1010_0101))
    );
    assert_eq!(parse_text("i8", "-128i8"), Ok(Value::Int(-128)));
    assert_eq!(parse_text("u8", "255u8"), Ok(Value::Int(255)));
    assert_eq!(parse_text("f32", "1.5f32"), Ok(Value::floating(1.5)));
    assert_eq!(parse_text("hex_f32", "0x1f32"), Ok(Value::Int(0x1f32)));
    assert_eq!(
        parse_text("min_i128", "-170141183460469231731687303715884105728"),
        Ok(Value::Int(i128::MIN)),
    );
    assert_eq!(
        parse_text("big", "-0x100000000000000000000000000000000n"),
        Ok(Value::BigInt(
            BigInt::parse("-340282366920938463463374607431768211456").expect("valid")
        )),
    );

    // 1-tuples match real Flick syntax `(1,)`.
    let single = parse_text("one_tuple", "(1,)").expect("1-tuple");
    assert_eq!(single, mk_tuple([Value::Int(1)]));
    assert_eq!(render_text(&single), "(1,)");
    assert_eq!(pretty_text(&single), "(1,)");

    assert!(parse_text("bad_dot1", ".5").is_err());
    assert!(parse_text("bad_dot2", "5.").is_err());
    assert!(parse_text("bad_oct", "010").is_err());
    assert!(parse_text("bad_u8_hi", "256u8").is_err());
    assert!(parse_text("bad_u8_neg", "-1u8").is_err());

    // Strings: raw, multiline dedent, escapes.
    assert_eq!(
        parse_text("raw", "r#\"say \"hi\"\"#"),
        Ok(Value::string("say \"hi\"")),
    );
    let multi = "\"\"\"\n    first\n      second\n\n    \\u{20}third\n    \"\"\"";
    assert_eq!(
        parse_text("multi", multi),
        Ok(Value::string("first\n  second\n\n third")),
    );
    assert!(parse_text("interp", r#""hi \{name}""#).is_err());
    assert!(parse_text("null_digit", r#""\05""#).is_err());
}

#[test]
fn streaming_parser_and_fixture_round_trip() {
    let mut parser = Parser::new("stream", "1 (2, 3)");
    assert_eq!(parser.parse_value(), Ok(Value::Int(1)));
    assert_eq!(
        parser.parse_value(),
        Ok(mk_tuple([Value::Int(2), Value::Int(3)])),
    );
    assert_eq!(parser.remaining(), "");

    let fixture = include_str!("../fixtures/example.fln");
    let ast = parse_text("example.fln", fixture).expect("example.fln parses");
    assert_eq!(parse_text("rendered", &render_text(&ast)), Ok(ast.clone()));
    assert_eq!(parse_text("pretty", &pretty_text(&ast)), Ok(ast));
}

#[test]
fn float_finiteness_strict_rendering_and_ordering() {
    let neg_zero = Float::new(-0.0);
    let pos_zero = Float::new(0.0);
    assert_eq!(neg_zero, pos_zero);

    let nan1 = Float::new(f64::NAN);
    let nan2 = Float::new(f64::from_bits(0x7ff8_0000_0000_0001));
    assert_eq!(nan1, nan2);
    assert!(nan1 > Float::new(f64::INFINITY));

    assert!(Float::try_new(1.5).is_ok());
    assert!(Float::try_new(f64::NAN).is_err());
    assert!(Float::try_new(f64::INFINITY).is_err());
    assert!(Float::try_new(f64::NEG_INFINITY).is_err());

    assert_eq!(
        try_render_text(&Value::floating(f64::NAN), RenderMode::Fln),
        Err(RenderError::NonFiniteFloat),
    );
    assert_eq!(
        try_pretty_text(
            &Value::Int(i128::MAX),
            LayoutOptions::flick(),
            RenderMode::StrictFlick,
        ),
        Err(RenderError::IntOutOfFlickRange(i128::MAX)),
    );
    assert_eq!(
        try_render_text(&Value::Int(i128::from(u64::MAX)), RenderMode::StrictFlick),
        Ok(u64::MAX.to_string()),
    );
    assert_eq!(
        try_render_text(&Value::Int(i128::from(i64::MIN)), RenderMode::StrictFlick),
        Ok(i64::MIN.to_string()),
    );

    assert!(BigInt::from(-10_i32) < BigInt::from(-2_i32));
    assert!(BigInt::from(2_i32) < BigInt::from(10_i32));
}

#[test]
fn strict_rendering_validates_record_fields_and_constructors() {
    // Invalid record keys (keywords, numbered placeholders, kebab-case, empty) are rejected.
    for bad_key in ["type", "_", "_1", "_01", "_256", "bad-key", ""] {
        let rec = mk_record([(bad_key, Value::Int(1))]);
        assert_eq!(
            try_render_text(&rec, RenderMode::Fln),
            Err(RenderError::InvalidRecordField(bad_key.to_owned())),
            "Fln mode should reject record key {bad_key:?}"
        );
        assert_eq!(
            try_render_text(&rec, RenderMode::StrictFlick),
            Err(RenderError::InvalidRecordField(bad_key.to_owned())),
            "StrictFlick mode should reject record key {bad_key:?}"
        );
    }
    // Valid Flick record labels (including the 4 record-label keywords) succeed.
    let valid_rec = mk_record([
        ("orelse", Value::Int(1)),
        ("catch", Value::Int(2)),
        ("echo", Value::Int(3)),
        ("todo", Value::Int(4)),
        ("_1_value", Value::Int(5)),
        ("Host", Value::Int(6)),
    ]);
    assert!(try_render_text(&valid_rec, RenderMode::StrictFlick).is_ok());

    // Invalid constructor names and module path segments are rejected.
    for bad_con in ["lower", "_Con", "Bad-Name", "123", ""] {
        let bad_name = Value::unit_constructor(bad_con);
        assert_eq!(
            try_render_text(&bad_name, RenderMode::StrictFlick),
            Err(RenderError::InvalidConstructorName(bad_con.to_owned())),
        );
        let bad_seg = Value::qualified_constructor([bad_con], "Ok", []);
        assert_eq!(
            try_render_text(&bad_seg, RenderMode::Fln),
            Err(RenderError::InvalidConstructorName(bad_con.to_owned())),
        );
    }
}

#[test]
fn fallible_rendering_rejects_empty_tuples_bad_suffixes_raw_literals_and_duplicates() {
    // Spanned fallible rendering also rejects duplicate fields, empty tuples, invalid suffixes, and raw literals.
    assert_eq!(
        try_render_text(&Value::Tuple(Vec::new()), RenderMode::Fln),
        Err(RenderError::EmptyTuple),
    );
    let empty_spanned_tuple =
        SpannedValue::new(SpannedValueKind::Tuple(Vec::new()), Span::new(0, 2));
    assert_eq!(
        try_render_spanned_text(&empty_spanned_tuple, RenderMode::Fln),
        Err(RenderError::EmptyTuple),
    );

    let bad_int_range = SpannedValue::new(
        SpannedValueKind::int_with_suffix(500, NumSuffix::Int8),
        Span::new(0, 5),
    );
    assert_eq!(
        try_render_spanned_text(&bad_int_range, RenderMode::Fln),
        Err(RenderError::InvalidNumberSuffix {
            value: "500".to_owned(),
            suffix: NumSuffix::Int8,
        }),
    );

    let bad_unsigned_neg = SpannedValue::new(
        SpannedValueKind::int_with_suffix(-1, NumSuffix::UInt8),
        Span::new(0, 4),
    );
    assert_eq!(
        try_render_spanned_text(&bad_unsigned_neg, RenderMode::Fln),
        Err(RenderError::InvalidNumberSuffix {
            value: "-1".to_owned(),
            suffix: NumSuffix::UInt8,
        }),
    );

    let float_suffix_on_int = SpannedValue::new(
        SpannedValueKind::int_with_suffix(42, NumSuffix::Float32),
        Span::new(0, 5),
    );
    assert_eq!(
        try_render_spanned_text(&float_suffix_on_int, RenderMode::Fln),
        Err(RenderError::InvalidNumberSuffix {
            value: "42".to_owned(),
            suffix: NumSuffix::Float32,
        }),
    );

    let int_suffix_on_float = SpannedValue::new(
        SpannedValueKind::Float {
            value: Float::new(1.5),
            suffix: Some(NumSuffix::Int32),
            raw: None,
        },
        Span::new(0, 6),
    );
    assert_eq!(
        try_render_spanned_text(&int_suffix_on_float, RenderMode::Fln),
        Err(RenderError::InvalidNumberSuffix {
            value: "1.5".to_owned(),
            suffix: NumSuffix::Int32,
        }),
    );

    let bad_raw_int = SpannedValue::new(
        SpannedValueKind::Int {
            value: 42,
            suffix: None,
            raw: Some("0x10".to_owned()),
        },
        Span::new(0, 4),
    );
    assert_eq!(
        try_render_spanned_text(&bad_raw_int, RenderMode::Fln),
        Err(RenderError::InvalidRawLiteral("0x10".to_owned())),
    );

    let dup_spanned = SpannedValue::new(
        SpannedValueKind::Record(vec![
            SpannedField {
                name: Spanned::new("a".to_owned(), Span::new(2, 3)),
                value: SpannedValue::new(SpannedValueKind::int(1), Span::new(6, 7)),
                span: Span::new(2, 7),
            },
            SpannedField {
                name: Spanned::new("a".to_owned(), Span::new(9, 10)),
                value: SpannedValue::new(SpannedValueKind::int(2), Span::new(13, 14)),
                span: Span::new(9, 14),
            },
        ]),
        Span::new(0, 16),
    );
    assert_eq!(
        try_render_spanned_text(&dup_spanned, RenderMode::Fln),
        Err(RenderError::DuplicateRecordField("a".to_owned())),
    );
    let parsed_ok = parse_spanned("ok.fln", "App.Config { a = 1i8 }").expect("valid");
    assert_eq!(
        try_pretty_spanned_text(&parsed_ok, LayoutOptions::flick(), RenderMode::StrictFlick),
        Ok("App.Config { a = 1i8 }".to_owned()),
    );
}

#[test]
fn pretty_formatting_hugs_trailing_braces_and_supports_headers() {
    let input = r#"App.Config { host = "localhost"; port = 8080; tags = ["alpha", "beta", "gamma", "delta"] }"#;
    let ast = parse_text("snap.fln", input).expect("valid");
    let opts = LayoutOptions {
        page_width: PageWidth::AvailablePerLine {
            line_width: 40,
            ribbon_fraction: 1.0,
        },
    };
    let expected = "\
App.Config {
  host = \"localhost\"
  port = 8080
  tags = [
    \"alpha\",
    \"beta\",
    \"gamma\",
    \"delta\",
  ]
}";
    assert_eq!(pretty_text_with_options(&ast, opts), expected);
    assert_eq!(parse_text("reparse_snap", expected), Ok(ast.clone()));

    // Header comments and Flick 100-column preset.
    assert_eq!(
        LayoutOptions::flick().page_width,
        PageWidth::AvailablePerLine {
            line_width: FLICK_LINE_WIDTH,
            ribbon_fraction: 1.0,
        }
    );
    let with_hdr = pretty_with_header(
        &ast,
        &["Written by `flick install`.", ""],
        LayoutOptions::flick(),
    );
    assert!(with_hdr.starts_with("// Written by `flick install`.\n//\nApp.Config {"));
    assert_eq!(parse_text("with_hdr", &with_hdr), Ok(ast));

    // Lazy indentation omits trailing spaces on blank lines.
    let doc = Doc::nest(
        4,
        Doc::concat(vec![
            Doc::text("a"),
            Doc::hard_line(),
            Doc::hard_line(),
            Doc::text("b"),
        ]),
    );
    assert_eq!(doc.render(LayoutOptions::default()), "a\n\n    b");
}

#[test]
fn spanned_ast_preserves_spans_suffixes_and_field_order() {
    let src = "App.Cfg { z = 42i8; a = 1.5f32 }";
    let spanned = parse_spanned("cfg.fln", src).expect("valid spanned");
    assert_eq!(&src[spanned.span.range()], src);
    assert_eq!(render_spanned_text(&spanned), src);
    assert_eq!(pretty_spanned_text(&spanned), src);

    let SpannedValueKind::Constructor(con) = &spanned.kind else {
        panic!("expected constructor");
    };
    assert_eq!(&src[con.path[0].span().range()], "App");
    assert_eq!(&src[con.name.span().range()], "Cfg");
    let SpannedValueKind::Record(fields) = &con.args[0].kind else {
        panic!("expected record");
    };
    assert_eq!(fields[0].name.get_ref(), "z");
    assert_eq!(&src[fields[0].name.span().range()], "z");
    assert_eq!(&src[fields[0].span.range()], "z = 42i8");
    assert_eq!(
        fields[0].value.kind,
        SpannedValueKind::Int {
            value: 42,
            suffix: Some(NumSuffix::Int8),
            raw: None,
        }
    );
    assert_eq!(fields[1].name.get_ref(), "a");
    assert_eq!(
        fields[1].value.kind,
        SpannedValueKind::Float {
            value: Float::new(1.5),
            suffix: Some(NumSuffix::Float32),
            raw: None,
        }
    );

    // `FromStr` works for both `Value` and `SpannedValue`.
    let parsed_val: Value = "{ x = 0xFF; y = r#\"ok\"# }"
        .parse()
        .expect("Value FromStr");
    let parsed_sp: SpannedValue = "{ x = 0xFF; y = r#\"ok\"# }"
        .parse()
        .expect("SpannedValue FromStr");
    assert_eq!(parsed_sp.to_value(), parsed_val);
    assert_eq!(
        render_spanned_text(&parsed_sp),
        "{ x = 0xFF; y = r#\"ok\"# }"
    );
}

#[test]
fn spanned_rendering_and_format_text_preserve_literal_styles() {
    let rich = "\
App.Spec {
  hex = 0xFF_00
  neg_hex = -0x10
  oct = 0o755
  bin = 0b1010_0101u16
  grouped = 1_000_000i64
  neg_zero_arg = Some (-0)
  neg_zero_big = Some (-0n)
  big = 10_000_000_000_000_000_000_000n
  hex_big = 0xDEAD_BEEFn
  sci = 1.5e-3
  f32_lit = 0.1f32
  raw_one = r#\"^[a-z]+$\"#
  raw_multi = r#\"line1
line2
  indented\"#
  multi = \"\"\"
    Hello from FLN
      strict Flick data subset

    tail
    \"\"\"
  hugged = Some \"\"\"
    body line
    \"\"\"
}";
    let orig_ast = parse_text("rich.fln", rich).expect("rich parses");
    let spanned = parse_spanned("rich.fln", rich).expect("rich spanned parses");

    // Both `pretty_spanned_text` and `format_text` preserve all literal forms.
    let pretty = pretty_spanned_text_with_options(&spanned, LayoutOptions::flick());
    assert_eq!(pretty, rich);
    assert_eq!(
        format_text_with_options("rich.fln", rich, LayoutOptions::flick()),
        Ok(rich.to_owned()),
    );
    assert_eq!(parse_text("reparse_rich", &pretty), Ok(orig_ast.clone()));

    // `try_render_spanned_text` also succeeds and round-trips to identical AST.
    let single = try_render_spanned_text(&spanned, RenderMode::StrictFlick).expect("valid strict");
    assert_eq!(parse_text("reparse_single", &single), Ok(orig_ast));

    // Overflowing float literals are rejected during parsing rather than producing `inf`.
    assert!(parse_text("inf_f64", "1e9999").is_err());
    assert!(parse_text("inf_f32", "1e50f32").is_err());
    assert!(parse_text("neg_inf", "-1e9999").is_err());

    // Regression: `\r\r\n` inside comments, multiline strings, and raw strings stays AST-preserving and idempotent.
    let cr_cases = [
        "// comment with trailing cr\r\r\nApp.Ok 1",
        "L \"\"\"\n  a\r\r\n  b\n  \"\"\"",
        "L r#\"a\r\r\nb\"#",
    ];
    for src in cr_cases {
        let orig = parse_text("cr", src).expect("cr parses");
        let first = format_text("cr", src).expect("cr formats");
        assert_eq!(parse_text("cr_reparse", &first), Ok(orig));
        assert_eq!(format_text("cr_second", &first), Ok(first));
    }

    // Hand-constructed raw & multiline strings without `raw` render cleanly and round-trip.
    let constructed = SpannedValue::new(
        SpannedValueKind::Record(vec![
            SpannedField {
                name: Spanned::new("raw_q".to_owned(), Span::default()),
                value: SpannedValue::new(
                    SpannedValueKind::raw_string(r##"has "quotes" and "#""##, 1),
                    Span::default(),
                ),
                span: Span::default(),
            },
            SpannedField {
                name: Spanned::new("ml".to_owned(), Span::default()),
                value: SpannedValue::new(
                    SpannedValueKind::multiline_string("line1\n  line2\n   \n\"\"\"end"),
                    Span::default(),
                ),
                span: Span::default(),
            },
        ]),
        Span::default(),
    );
    let rendered_constructed = try_pretty_spanned_text(
        &constructed,
        LayoutOptions::flick(),
        RenderMode::StrictFlick,
    )
    .expect("constructed renders");
    assert!(rendered_constructed.contains("r##\""));
    assert!(rendered_constructed.contains("\"\"\""));
    assert_eq!(
        parse_text("constructed", &rendered_constructed),
        Ok(constructed.to_value()),
    );
}

#[test]
fn parse_spanned_recover_collects_multiple_errors_and_partial_tree() {
    let src = "{\n  ok = 1\n  type = 2\n  dup = 3\n  dup = 4\n  bad = 010\n  tail = \"hi\"\n}";
    let out = parse_spanned_recover("broken.fln", src);
    assert!(
        out.errors.len() >= 3,
        "expected lex + keyword + duplicate errors, got: {:?}",
        out.errors
    );
    assert!(
        out.errors
            .iter()
            .any(|e| &src[e.span().range()] == "type" && e.span() != Span::default()),
        "keyword error span: {:?}",
        out.errors
    );
    assert!(
        out.errors.iter().any(|e| &src[e.span().range()] == "010"),
        "leading zero error span: {:?}",
        out.errors
    );
    let partial = out.value.expect("partial record recovered");
    let SpannedValueKind::Record(ref fields) = partial.kind else {
        panic!("expected partial record");
    };
    let names: Vec<&str> = fields.iter().map(|f| f.name.get_ref().as_str()).collect();
    assert!(names.contains(&"ok"));
    assert!(names.contains(&"dup"));
    assert!(names.contains(&"tail"));
}

#[test]
fn parse_limits_enforce_size_depth_nodes_and_collection_len() {
    let defaults = ParseLimits::default();
    assert_eq!(defaults.max_depth, 200);
    assert_eq!(defaults.max_nodes, 100_000);
    assert_eq!(defaults.max_collection_len, 10_000);
    assert_eq!(defaults.max_input_size, 16 * 1024 * 1024);

    // Input size limit.
    let small_input = ParseLimits {
        max_input_size: 4,
        ..ParseLimits::default()
    };
    assert_eq!(
        parse_text_with_limits("ok", "1234", small_input),
        Ok(Value::Int(1234))
    );
    let err = parse_text_with_limits("big", "12345", small_input).expect_err("input too large");
    assert!(err.message().contains("input size"), "got: {err}");
    let rec_out = parse_spanned_recover_with_limits("big", "12345", small_input);
    assert!(rec_out.value.is_none());
    assert_eq!(rec_out.errors.len(), 1);

    // Nesting depth limit.
    let shallow = ParseLimits {
        max_depth: 1,
        ..ParseLimits::default()
    };
    assert!(parse_text_with_limits("ok_list", "[1, 2]", shallow).is_ok());
    assert!(parse_text_with_limits("ok_rec", "{ a = 1 }", shallow).is_ok());
    assert!(parse_text_with_limits("ok_con", "Some 1", shallow).is_ok());
    for deep in ["[[1]]", "{ a = { b = 1 } }", "((1))", "Some (Ok 1)"] {
        let err = parse_text_with_limits("deep", deep, shallow).expect_err("depth exceeded");
        assert!(
            err.message().contains("maximum nesting depth"),
            "input {deep}: {err}"
        );
    }

    // Node budget limit: `[1, 2]` has 3 nodes (List, 1, 2).
    let three_nodes = ParseLimits {
        max_nodes: 3,
        ..ParseLimits::default()
    };
    assert!(parse_spanned_with_limits("ok3", "[1, 2]", three_nodes).is_ok());
    let err = parse_text_with_limits("too_many", "[1, 2, 3]", three_nodes).expect_err("node cap");
    assert!(err.message().contains("node count"), "got: {err}");
    let rec_nodes = parse_spanned_recover_with_limits("rec_nodes", "[1, 2, 3, 4, 5]", three_nodes);
    assert_eq!(rec_nodes.errors.len(), 1, "should stop at first node limit");

    // Collection length limit (list, tuple, record, constructor args).
    let len2 = ParseLimits {
        max_collection_len: 2,
        ..ParseLimits::default()
    };
    assert!(parse_text_with_limits("ok_l", "[1, 2]", len2).is_ok());
    assert!(parse_text_with_limits("ok_t", "(1, 2)", len2).is_ok());
    assert!(parse_text_with_limits("ok_r", "{ a = 1; b = 2 }", len2).is_ok());
    assert!(parse_text_with_limits("ok_c", "Con 1 2", len2).is_ok());
    for over in [
        "[1, 2, 3]",
        "(1, 2, 3)",
        "{ a = 1; b = 2; c = 3 }",
        "Con 1 2 3",
    ] {
        let err = parse_text_with_limits("over", over, len2).expect_err("collection cap");
        assert!(
            err.message().contains("length exceeds"),
            "input {over}: {err}"
        );
    }
    let rec_len = parse_spanned_recover_with_limits("rec_len", "[1, 2, 3, 4, 5]", len2);
    assert_eq!(rec_len.errors.len(), 1);

    // Typed decode wrappers forward limits.
    assert!(decode_text_with_limits::<Vec<i64>>("ok", "[1, 2]", len2).is_ok());
    assert!(decode_text_with_limits::<Vec<i64>>("err", "[1, 2, 3]", len2).is_err());
    assert!(decode_spanned_with_limits::<Vec<i64>>("err", "[1, 2, 3]", len2).is_err());
}

#[test]
fn comment_scanners_ignore_strings_and_detect_nested_comments() {
    let no_comments = r##"App.Cfg {
  url = "https://example.com/*not*/"
  raw = r#"// also not a comment /* nope */"#
  multi = """
    // inside multiline
    /* nested */
    """
}"##;
    assert!(!contains_comments(no_comments));
    assert!(collect_comments(no_comments).is_empty());

    let with_comments = "\
// line
/// doc
App.Cfg {
  /* outer /* inner */ end */
  url = \"https://example.com\"
}";
    assert!(contains_comments(with_comments));
    let comments = collect_comments(with_comments);
    let summary: Vec<(CommentKind, &str)> = comments
        .iter()
        .map(|c| (c.kind, c.text(with_comments)))
        .collect();
    assert_eq!(
        summary,
        vec![
            (CommentKind::Line, "// line"),
            (CommentKind::Doc, "/// doc"),
            (CommentKind::Block, "/* outer /* inner */ end */"),
        ]
    );
}

#[test]
fn format_text_preserves_comments_across_records_lists_tuples_and_constructors() {
    let cases = [
        // Header + blank line + sections + trailing EOF comment.
        "\
// Header line 1
/// Header doc

App.Config {
  // Server
  host = \"localhost\" // default host
  port = 8080i32

  // Routes
  routes = [
    // root
    \"/\", // home
    \"/health\",
    // end routes
  ]

  // Single-element tuple
  single = (
    1, // only
  )

  /* multi-line
     block comment
  */
  nested = Some (
    // inner constructor
    Ok 42
  )

  // trailing inside record
}

// Footer",
        // Inline single-line block comments stay compact when fitting on one line.
        "{ a = /* val */ 1 /* note */; /* before b */ b = 2 }",
        "[1 /* one */, /* two */ 2]",
        "App.Point /* x */ (-1) /* y */ 2",
        // Empty containers with comments.
        "{\n  // empty record\n}",
        "[\n  // empty list\n]",
        "(\n  // empty unit\n)",
        // Trailing comment on root line.
        "App.Config { a = 1 } // root eol",
        // Comments around `=` and inside redundant parens.
        "{\n  a =\n    // rhs comment\n    1\n  b = (\n    2 // paren eol\n  )\n}",
    ];

    for (idx, src) in cases.iter().enumerate() {
        let orig_ast = parse_text("case", src).expect("case parses");
        let orig_comments: Vec<String> = collect_comments(src)
            .iter()
            .map(|c| normalize_comment(c.text(src)))
            .collect();

        let formatted = format_text("case", src).expect("formats cleanly");
        let reparsed = parse_text("reparsed", &formatted)
            .unwrap_or_else(|e| panic!("case {idx} invalid FLN:\n{formatted}\nerr: {e}"));
        assert_eq!(reparsed, orig_ast, "case {idx} AST changed:\n{formatted}");

        let formatted_comments: Vec<String> = collect_comments(&formatted)
            .iter()
            .map(|c| normalize_comment(c.text(&formatted)))
            .collect();
        assert_eq!(
            formatted_comments, orig_comments,
            "case {idx} comments changed:\n{formatted}"
        );

        let second = format_text("second", &formatted).expect("second format");
        assert_eq!(second, formatted, "case {idx} not idempotent");
    }

    // Comment-free documents format identically to `pretty_spanned_text`.
    let plain = "App.Config { z = 42i8; a = 1.5f32 }";
    let spanned = parse_spanned("plain", plain).expect("plain");
    assert_eq!(
        format_text("plain", plain).expect("format plain"),
        pretty_spanned_text(&spanned),
    );

    // Brace-hugging constructor records stay hugged with interior comments, and
    // trailing root footer comments do not force a short single-line root to break.
    let hugged = "// App settings\nApp.Config {\n  // listening port\n  port = 8080\n}";
    assert_eq!(format_text("hugged", hugged).expect("hugged"), hugged);
    let short_with_footer = "App.Config { a = 1 }\n// Footer";
    assert_eq!(
        format_text("footer", short_with_footer).expect("footer"),
        short_with_footer
    );

    // Real fixture preserves header, nested block comment, raw/multiline strings, and underscores.
    let fixture = include_str!("../fixtures/example.fln");
    let formatted_fixture =
        format_text_with_options("example.fln", fixture, LayoutOptions::flick())
            .expect("format example.fln");
    assert!(formatted_fixture.contains("// Sample FLN configuration"));
    assert!(formatted_fixture.contains("/* nested /* block */ comment */"));
    assert!(formatted_fixture.contains("10_000_000_000_000_000_000_000n"));
    assert!(formatted_fixture.contains("r#\"^[a-z]+$\"#"));
    assert!(formatted_fixture.contains("\"\"\"\n    Hello from FLN"));
    assert_eq!(
        parse_text("reparse_fixture", &formatted_fixture),
        parse_text("orig_fixture", fixture),
    );
    assert_eq!(
        format_text_with_options("example2.fln", &formatted_fixture, LayoutOptions::flick()),
        Ok(formatted_fixture),
    );

    // `format_text_with_limits` enforces resource bounds.
    let tiny = ParseLimits {
        max_nodes: 1,
        ..ParseLimits::default()
    };
    assert!(format_text_with_limits("tiny", "[1, 2]", LayoutOptions::default(), tiny).is_err());
}

fn normalize_comment(raw: &str) -> String {
    raw.lines().map(str::trim).collect::<Vec<_>>().join("\n")
}

fn inject_comments(value: &Value, seed: u64) -> String {
    let mut out = String::new();
    let mut state = seed.wrapping_add(1);
    let mut next = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        state >> 33
    };
    let mut counter = 0_usize;
    let mut mk_comment = |kind: u64| {
        counter += 1;
        match kind % 4 {
            0 => format!("// line_{counter}"),
            1 => format!("/// doc_{counter}"),
            2 => format!("/* blk_{counter} */"),
            _ => format!("/* multi_{counter}\n   body_{counter} */"),
        }
    };

    if next().is_multiple_of(2) {
        out.push_str(&mk_comment(next()));
        out.push('\n');
    }
    write_commented_value(value, 0, &mut out, &mut next, &mut mk_comment);
    if next().is_multiple_of(2) {
        out.push('\n');
        out.push_str(&mk_comment(next()));
    }
    out
}

fn write_commented_seq(
    open: &str,
    close: &str,
    items: &[Value],
    indent: usize,
    out: &mut String,
    next: &mut impl FnMut() -> u64,
    mk_comment: &mut impl FnMut(u64) -> String,
) {
    let pad = " ".repeat(indent);
    let inner_pad = " ".repeat(indent + 2);
    out.push_str(open);
    out.push('\n');
    for item in items {
        if next().is_multiple_of(3) {
            out.push_str(&inner_pad);
            out.push_str(&mk_comment(next()));
            out.push('\n');
        }
        out.push_str(&inner_pad);
        write_commented_value(item, indent + 2, out, next, mk_comment);
        out.push(',');
        if next().is_multiple_of(3) {
            out.push(' ');
            out.push_str(&mk_comment(next()));
        }
        out.push('\n');
    }
    if next().is_multiple_of(4) {
        out.push_str(&inner_pad);
        out.push_str(&mk_comment(next()));
        out.push('\n');
    }
    out.push_str(&pad);
    out.push_str(close);
}

fn write_commented_value(
    value: &Value,
    indent: usize,
    out: &mut String,
    next: &mut impl FnMut() -> u64,
    mk_comment: &mut impl FnMut(u64) -> String,
) {
    let pad = " ".repeat(indent);
    let inner_pad = " ".repeat(indent + 2);
    match value {
        Value::List(items) if !items.is_empty() => {
            write_commented_seq("[", "]", items, indent, out, next, mk_comment);
        }
        Value::Tuple(items) if !items.is_empty() => {
            write_commented_seq("(", ")", items, indent, out, next, mk_comment);
        }
        Value::Record(fields) if !fields.is_empty() => {
            out.push_str("{\n");
            for (k, v) in fields {
                if next().is_multiple_of(3) {
                    out.push_str(&inner_pad);
                    out.push_str(&mk_comment(next()));
                    out.push('\n');
                }
                out.push_str(&inner_pad);
                out.push_str(k);
                out.push_str(" = ");
                write_commented_value(v, indent + 2, out, next, mk_comment);
                if next().is_multiple_of(3) {
                    out.push(' ');
                    out.push_str(&mk_comment(next()));
                }
                out.push('\n');
            }
            if next().is_multiple_of(4) {
                out.push_str(&inner_pad);
                out.push_str(&mk_comment(next()));
                out.push('\n');
            }
            out.push_str(&pad);
            out.push('}');
        }
        Value::Constructor(con) if !con.args.is_empty() => {
            out.push_str(&con.full_name());
            for arg in &con.args {
                out.push('\n');
                if next().is_multiple_of(3) {
                    out.push_str(&inner_pad);
                    out.push_str(&mk_comment(next()));
                    out.push('\n');
                }
                out.push_str(&inner_pad);
                let needs_parens = matches!(
                    arg,
                    Value::Int(n) if *n < 0
                ) || matches!(arg, Value::BigInt(b) if b.is_negative())
                    || matches!(arg, Value::Float(f) if f.into_inner().is_sign_negative())
                    || matches!(arg, Value::Constructor(c) if !c.args.is_empty());
                if needs_parens {
                    out.push('(');
                    write_commented_value(arg, indent + 2, out, next, mk_comment);
                    out.push(')');
                } else {
                    write_commented_value(arg, indent + 2, out, next, mk_comment);
                }
            }
        }
        Value::Int(n) if *n >= 0 && next().is_multiple_of(3) => {
            let style = next() % 3;
            match style {
                0 => {
                    let _ = write!(out, "0x{n:X}");
                }
                1 => {
                    let _ = write!(out, "0o{n:o}");
                }
                _ => {
                    let _ = write!(out, "0b{n:b}");
                }
            }
        }
        Value::String(s) if !s.contains('\r') && !s.contains("\"#") && next().is_multiple_of(4) => {
            let _ = write!(out, "r#\"{s}\"#");
        }
        Value::String(s)
            if !s.contains('\r')
                && !s.contains("\"\"\"")
                && !s.contains('\\')
                && !s.ends_with('"')
                && !s
                    .lines()
                    .any(|l| !l.is_empty() && l.bytes().all(|b| b == b' '))
                && next().is_multiple_of(4) =>
        {
            out.push_str("\"\"\"\n");
            for line in s.split('\n') {
                if !line.is_empty() {
                    out.push_str(&inner_pad);
                    out.push_str(line);
                }
                out.push('\n');
            }
            out.push_str(&inner_pad);
            out.push_str("\"\"\"");
        }
        _ => out.push_str(&render_text(value)),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(160))]

    #[test]
    fn prop_format_preserves_ast_comments_and_idempotency(val in gen_value(), seed in any::<u64>()) {
        let src = inject_comments(&val, seed);
        let parsed = parse_text("<injected>", &src)
            .unwrap_or_else(|e| panic!("injected source failed to parse:\n{src}\nerr: {e}"));
        prop_assert_eq!(&parsed, &val);
        let orig_comments: Vec<String> = collect_comments(&src)
            .iter()
            .map(|c| normalize_comment(c.text(&src)))
            .collect();

        for opts in [
            LayoutOptions::default(),
            LayoutOptions {
                page_width: PageWidth::Unbounded,
            },
            LayoutOptions {
                page_width: PageWidth::AvailablePerLine {
                    line_width: 28,
                    ribbon_fraction: 1.0,
                },
            },
        ] {
            let formatted = format_text_with_options("<injected>", &src, opts)
                .unwrap_or_else(|e| panic!("format failed:\n{src}\nerr: {e}"));
            let reparsed = parse_text("<formatted>", &formatted)
                .unwrap_or_else(|e| panic!("reparse failed:\n{formatted}\nerr: {e}"));
            prop_assert_eq!(&reparsed, &val, "AST changed:\n{}", formatted);

            let formatted_comments: Vec<String> = collect_comments(&formatted)
                .iter()
                .map(|c| normalize_comment(c.text(&formatted)))
                .collect();
            prop_assert_eq!(
                formatted_comments,
                orig_comments.clone(),
                "comments changed:\nsrc:\n{}\nformatted:\n{}",
                src,
                formatted
            );

            let second = format_text_with_options("<formatted>", &formatted, opts)
                .unwrap_or_else(|e| panic!("second format failed:\n{formatted}\nerr: {e}"));
            prop_assert_eq!(second, formatted, "not idempotent");
        }
    }
}

#[test]
fn lexer_tabs_input_is_linear_in_fail_fast_and_recover() {
    let tabs = "\t".repeat(200_000);

    // Fail-fast stops on the very first tab without scanning the rest of the input.
    let err = parse_text("tabs.fln", &tabs).expect_err("tab rejected");
    assert_eq!(err.span(), Span::new(0, 1));
    assert_eq!(err.line(), 1);
    assert_eq!(err.column(), 1);

    // Recovery handles 200 KiB of tabs in linear time with exact line/column tracking.
    let out = parse_spanned_recover("tabs.fln", &tabs);
    assert!(!out.errors.is_empty());
    assert_eq!(out.errors[0].span(), Span::new(0, 1));
    let last = out.errors.last().expect("at least one error");
    assert_eq!(last.line(), 1);
    assert!(last.column() >= 1);
}

#[test]
fn format_unbounded_comments_multi_eol_parens_and_char_scanner() {
    let unbounded = LayoutOptions {
        page_width: PageWidth::Unbounded,
    };

    // Constructors and records with comments under `PageWidth::Unbounded` must stay parseable.
    let con_with_comments =
        "App.Config (\n  // first arg\n  1\n) {\n  // field comment\n  a = 2\n}\n";
    let formatted =
        format_text_with_options("unbounded.fln", con_with_comments, unbounded).expect("formats");
    assert_eq!(
        parse_text("reparse", &formatted).expect("reparses"),
        parse_text("orig", con_with_comments).expect("orig parses"),
    );
    assert_eq!(
        format_text_with_options("idem", &formatted, unbounded).expect("idempotent"),
        formatted
    );

    // Multiple trailing comments inside parens must stay on separate lines (never swallowed by `//`).
    let multi_eol = "(\n  1 // c1\n  // c2\n)\n";
    let formatted_eol = format_text("multi.fln", multi_eol).expect("formats");
    assert_eq!(
        parse_text("reparse", &formatted_eol).expect("reparses"),
        Value::Int(1)
    );
    let comments: Vec<&str> = collect_comments(&formatted_eol)
        .iter()
        .map(|c| c.text(&formatted_eol))
        .collect();
    assert_eq!(comments, vec!["// c1", "// c2"]);

    let mixed_eol = "(\n  1 // c1\n  /* c2 */\n)\n";
    let formatted_mixed = format_text("mixed.fln", mixed_eol).expect("formats");
    let mixed_comments: Vec<&str> = collect_comments(&formatted_mixed)
        .iter()
        .map(|c| c.text(&formatted_mixed))
        .collect();
    assert_eq!(mixed_comments, vec!["// c1", "/* c2 */"]);

    // `collect_comments` / `contains_comments` skip Flick char literals like `'"'` so quotes inside
    // `'...'` do not corrupt scanning.
    let char_src = r#"[ '"', '\'' ] // real comment"#;
    assert!(contains_comments(char_src));
    let char_comments: Vec<&str> = collect_comments(char_src)
        .iter()
        .map(|c| c.text(char_src))
        .collect();
    assert_eq!(char_comments, vec!["// real comment"]);

    let no_comment_char = r#"'"'"#;
    assert!(!contains_comments(no_comment_char));
    assert!(collect_comments(no_comment_char).is_empty());

    // Multi-line block comment trailing a multi-line raw string must format idempotently.
    let raw_blk = "{\n  a = r#\"\n\"# /* multi\n     body */\n}\n";
    let once = format_text("raw_blk.fln", raw_blk).expect("formats once");
    let twice = format_text("raw_blk.fln", &once).expect("formats twice");
    assert_eq!(twice, once);
}

#[test]
fn validate_spanned_rejects_f32_overflow_and_multiline_header() {
    let overflowing_f32 = SpannedValue::new(
        SpannedValueKind::Float {
            value: Float::new(1e50),
            suffix: Some(NumSuffix::Float32),
            raw: Some("1e50f32".to_owned()),
        },
        Span::new(0, 7),
    );
    assert!(matches!(
        validate_spanned_renderable(&overflowing_f32, RenderMode::Fln),
        Err(RenderError::InvalidNumberSuffix { .. })
    ));
    assert!(try_render_spanned_text(&overflowing_f32, RenderMode::Fln).is_err());

    // Subnormal / non-f32-exact f64 values tagged as `f32` must also be rejected so
    // `validate_spanned_renderable -> try_render_spanned_text -> parse` cannot lose precision.
    let underflowing_f32 = SpannedValue::new(
        SpannedValueKind::Float {
            value: Float::new(-4.619_032_735_845_264e-298),
            suffix: Some(NumSuffix::Float32),
            raw: None,
        },
        Span::new(0, 0),
    );
    assert!(matches!(
        validate_spanned_renderable(&underflowing_f32, RenderMode::Fln),
        Err(RenderError::InvalidNumberSuffix { .. })
    ));

    let val = parse_text("h", "{ a = 1 }").expect("parses");
    let headered = pretty_with_header(
        &val,
        &["line 1\nline 2", "line 3\r\nline 4"],
        LayoutOptions::default(),
    );
    assert!(headered.starts_with("// line 1\n// line 2\n// line 3\n// line 4\n"));
    assert_eq!(parse_text("h2", &headered).expect("header reparses"), val);

    let spanned = parse_spanned("h", "{ a = 0x10 }").expect("parses");
    let spanned_hdr =
        pretty_spanned_with_header(&spanned, &["top\nsecond"], LayoutOptions::default());
    assert!(spanned_hdr.starts_with("// top\n// second\n"));
    assert!(spanned_hdr.contains("0x10"));

    assert!(
        try_pretty_with_header(
            &val,
            &["ok\nheader"],
            LayoutOptions::default(),
            RenderMode::StrictFlick
        )
        .is_ok()
    );
    assert!(
        try_pretty_spanned_with_header(
            &spanned,
            &["ok\nheader"],
            LayoutOptions::default(),
            RenderMode::StrictFlick
        )
        .is_ok()
    );
}

#[test]
fn char_literals_parse_format_raw_preservation_and_strict_flick() {
    let src = r"{ a = 'x'; esc = '\''; nl = '\n'; rocket = '\u{1F680}' }";
    let ast = parse_text("chars.fln", src).expect("parses chars");
    assert_eq!(ast.get("a").and_then(Value::as_char), Some('x'));
    assert_eq!(ast.get("esc").and_then(Value::as_char), Some('\''));
    assert_eq!(ast.get("nl").and_then(Value::as_char), Some('\n'));
    assert_eq!(ast.get("rocket").and_then(Value::as_char), Some('🚀'));

    let rendered = try_render_text(&ast, RenderMode::StrictFlick).expect("strict flick renders");
    assert_eq!(parse_text("re", &rendered).expect("reparses"), ast);

    // Spanned AST preserves raw unicode escape form.
    let raw_src = r"'\u{41}'";
    let spanned = parse_spanned("c.fln", raw_src).expect("parses spanned char");
    assert_eq!(spanned.as_char(), Some('A'));
    assert_eq!(render_spanned_text(&spanned), raw_src);
    assert_eq!(format_text("c.fln", raw_src).expect("formats"), raw_src);
}

#[test]
fn line_index_and_diagnostic_rendering() {
    let src = "{\n  a = 1\n  b = 010\n}\n";
    let idx = LineIndex::new(src);
    assert_eq!(idx.line_col(src, 0), LineCol { line: 1, column: 1 });
    let pos = src.find("010").expect("010");
    assert_eq!(idx.line_col(src, pos), LineCol { line: 3, column: 7 });

    let err = parse_text("cfg.fln", src).expect_err("leading zero");
    let rendered = err.render(src);
    assert!(rendered.contains("cfg.fln:3:7"), "got:\n{rendered}");
    assert!(rendered.contains("  b = 010"), "got:\n{rendered}");
    assert!(rendered.contains("^^^"), "got:\n{rendered}");
}

#[test]
fn value_spanned_accessors_display_hash_and_iterative_drop() {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash as _, Hasher as _};

    let src = r#"{ flag = true; ch = 'z'; n = 42; s = "hi"; list = [1, 2]; tup = (1, 2) }"#;
    let val = parse_text("acc", src).expect("parses");
    assert_eq!(val.get("flag").and_then(Value::as_bool), Some(true));
    assert_eq!(val.get("ch").and_then(Value::as_char), Some('z'));
    assert_eq!(val.get("n").and_then(Value::as_int), Some(42));
    assert_eq!(val.get("s").and_then(Value::as_str), Some("hi"));
    assert_eq!(
        val.get("list").and_then(Value::as_list).map(<[Value]>::len),
        Some(2)
    );
    assert_eq!(
        val.get("tup").and_then(Value::as_tuple).map(<[Value]>::len),
        Some(2)
    );
    assert!(val.as_record().is_some());

    let sp = parse_spanned("acc", src).expect("spanned");
    assert_eq!(sp.get("flag").and_then(SpannedValue::as_bool), Some(true));
    assert_eq!(sp.get("ch").and_then(SpannedValue::as_char), Some('z'));
    assert_eq!(sp.get("n").and_then(SpannedValue::as_int), Some(42));
    assert_eq!(sp.get("s").and_then(SpannedValue::as_str), Some("hi"));
    assert_eq!(format!("{sp}"), render_spanned_text(&sp));

    let mut h1 = DefaultHasher::new();
    let mut h2 = DefaultHasher::new();
    sp.hash(&mut h1);
    sp.clone().hash(&mut h2);
    assert_eq!(h1.finish(), h2.finish());

    // Iterative Drop handles deep nesting (25,000 levels) without blowing the stack.
    let mut deep_val = Value::Int(0);
    let mut deep_sp = SpannedValue::new(
        SpannedValueKind::Int {
            value: 0,
            suffix: None,
            raw: None,
        },
        Span::new(0, 1),
    );
    let mut deep_doc = Doc::text("x");
    for _ in 0..25_000 {
        deep_val = Value::List(vec![deep_val]);
        deep_sp = SpannedValue::new(SpannedValueKind::List(vec![deep_sp]), Span::new(0, 1));
        deep_doc = Doc::group(Doc::nest(2, deep_doc));
    }
    drop(deep_val);
    drop(deep_sp);
    drop(deep_doc);
}

#[test]
fn formatter_inline_block_comments_preserve_offside_and_idempotency() {
    let cases = [
        // Leading / middle inline block comments in records that break across lines.
        r#"{ /* note */ first_field = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"; second_field = 2 }"#,
        r#"{ first_field = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"; /* note */ second_field = 2 }"#,
        "{\n  // heading\n  /* note */ first = 1; second = 2\n}",
        // Top-level inline block comments before multi-line containers & constructors.
        r#"/* header */ ["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"]"#,
        r#"/* header */ ("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")"#,
        r#"/* header */ App.Config "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb""#,
        // Parenthesized outer inline comments.
        r#"((/* a */ ["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"] /* b */))"#,
        // Comment before/after `=` with multi-line RHS constructor.
        "{\n  a = // c\n    /* d */ Bar \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\" \"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\"\n  b = 2\n}",
        "{\n  a\n    // c\n    = Bar \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\" \"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\"\n  b = 2\n}",
        "{\n  a\n    // c\n    /* d */ = Bar \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\" \"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\"\n  b = 2\n}",
        // Root trailing multi-line block comment idempotency.
        "App.Con \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\" \"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\" {\n  a = 1\n} /* a\n  b */",
    ];

    let widths = [
        LayoutOptions::default(),
        LayoutOptions {
            page_width: PageWidth::AvailablePerLine {
                line_width: 32,
                ribbon_fraction: 1.0,
            },
        },
        LayoutOptions {
            page_width: PageWidth::Unbounded,
        },
    ];

    for src in cases {
        let orig = parse_text("orig", src)
            .unwrap_or_else(|e| panic!("test input failed to parse:\n{src}\nerr: {e}"));
        for opts in widths {
            let formatted = format_text_with_options("fmt", src, opts)
                .unwrap_or_else(|e| panic!("format failed:\n{src}\nerr: {e}"));
            let reparsed = parse_text("reparse", &formatted).unwrap_or_else(|e| {
                panic!("formatted output is invalid FLN:\n{formatted}\nerr: {e}")
            });
            assert_eq!(reparsed, orig, "AST changed:\n{formatted}");
            let second = format_text_with_options("fmt2", &formatted, opts)
                .unwrap_or_else(|e| panic!("second format failed:\n{formatted}\nerr: {e}"));
            assert_eq!(
                second, formatted,
                "format not idempotent:\nfirst:\n{formatted}\nsecond:\n{second}"
            );
        }
    }
}

#[test]
fn ast_recovery_linear_escapes_iterative_convert_into_bigint_field_order_and_empty_depth() {
    // Thousands of invalid string escapes recover and render cleanly with shared LineIndex.
    let mut bad_str = String::with_capacity(4_002);
    bad_str.push('"');
    for _ in 0..2_000 {
        bad_str.push_str("\\q");
    }
    bad_str.push('"');
    let recovered = parse_spanned_recover("esc.fln", &bad_str);
    assert_eq!(recovered.errors.len(), 2_000);
    assert_eq!(recovered.errors[0].column(), 2);
    assert_eq!(recovered.errors[1_999].column(), 4_000);
    let idx = LineIndex::new(&bad_str);
    let first_rendered = recovered.errors[0].render_with_index(&bad_str, &idx);
    assert!(first_rendered.contains("esc.fln:1:2"), "{first_rendered}");

    // Deep SpannedValue::to_value and into_value are iterative (no stack overflow).
    let mut deep = SpannedValue::new(SpannedValueKind::Unit, Span::new(0, 2));
    for _ in 0..15_000 {
        deep = SpannedValue::new(SpannedValueKind::List(vec![deep]), Span::new(0, 2));
    }
    let cloned = deep.to_value();
    let owned = deep.into_value();
    let count_depth = |val: &Value| -> usize {
        use fln::functor::{ValueF, cata};
        cata(val, &mut |layer| match layer {
            ValueF::Unit => 1,
            ValueF::List(xs) => 1 + xs.into_iter().sum::<usize>(),
            _ => 0,
        })
    };
    assert_eq!(count_depth(&cloned), 15_001);
    assert_eq!(count_depth(&owned), 15_001);

    // `Value::into_bigint` consumes Value::BigInt.
    let big = BigInt::parse("987654321098765432109876543210n").expect("big");
    assert_eq!(Value::BigInt(big.clone()).into_bigint(), Some(big));
    assert_eq!(Value::Int(1).into_bigint(), None);

    // `SpannedValue::field` matches `to_value()`/`into_value()` last-wins on duplicate manual fields.
    let dup = SpannedValue::new(
        SpannedValueKind::Record(vec![
            SpannedField {
                name: Spanned::new("x".to_owned(), Span::new(0, 1)),
                value: SpannedValue::new(
                    SpannedValueKind::Int {
                        value: 1,
                        suffix: None,
                        raw: None,
                    },
                    Span::new(4, 5),
                ),
                span: Span::new(0, 5),
            },
            SpannedField {
                name: Spanned::new("x".to_owned(), Span::new(7, 8)),
                value: SpannedValue::new(
                    SpannedValueKind::Int {
                        value: 2,
                        suffix: None,
                        raw: None,
                    },
                    Span::new(11, 12),
                ),
                span: Span::new(7, 12),
            },
        ]),
        Span::new(0, 12),
    );
    assert_eq!(dup.field("x").and_then(|f| f.value.as_int()), Some(2));
    assert_eq!(dup.get("x").and_then(SpannedValue::as_int), Some(2));
    assert_eq!(dup.to_value().get("x").and_then(Value::as_int), Some(2));

    // `max_depth: 0` treats empty `[]` consistently with `()` and `{}`.
    let zero_depth = ParseLimits {
        max_depth: 0,
        ..ParseLimits::default()
    };
    assert_eq!(
        parse_text_with_limits("u", "()", zero_depth),
        Ok(Value::Unit)
    );
    assert_eq!(
        parse_text_with_limits("l", "[]", zero_depth),
        Ok(Value::List(Vec::new()))
    );
    assert_eq!(
        parse_text_with_limits("r", "{}", zero_depth),
        Ok(Value::Record(BTreeMap::new()))
    );
    assert!(parse_text_with_limits("l1", "[1]", zero_depth).is_err());
}

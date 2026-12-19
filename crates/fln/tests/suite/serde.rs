use std::collections::{BTreeMap, HashMap};

use fln::serde::{
    from_spanned_str, from_spanned_value, from_str, from_value, to_string, to_string_pretty,
    to_string_strict, to_value,
};
use fln::{
    BigInt, Error, LayoutOptions, PathSegment, Span, Spanned, Value, parse_spanned, parse_text,
};
use serde::{Deserialize, Serialize};

#[test]
fn primitives_tuples_arrays_options_and_bigint_round_trip() {
    type NestedOpt = Option<Option<i32>>;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Primitives {
        unit: (),
        flag: bool,
        small: i8,
        big_signed: i128,
        max_u128: u128,
        huge: BigInt,
        ratio: f64,
        letter: char,
        single: (i32,),
        pair: (bool, String),
        fixed: [u8; 3],
        nested_opt: (NestedOpt, NestedOpt, NestedOpt),
        span: Span,
        raw: Value,
    }

    #[derive(Debug, PartialEq, Eq, Deserialize)]
    struct FlatOpts {
        #[serde(default)]
        present: Option<String>,
        #[serde(default)]
        missing: Option<String>,
        explicit_none: Option<i32>,
        explicit_some: Option<i32>,
    }

    let sample = Primitives {
        unit: (),
        flag: true,
        small: -7,
        big_signed: i128::MIN,
        max_u128: u128::MAX,
        huge: BigInt::parse("1234567890123456789012345678901234567890n").expect("bigint"),
        ratio: 3.25,
        letter: 'λ',
        single: (42,),
        pair: (false, "ok".to_owned()),
        fixed: [1, 2, 3],
        nested_opt: (None, Some(None), Some(Some(9))),
        span: Span::new(4, 12),
        raw: parse_text("raw", r#"{ a = [1, 2]; b = "hi" }"#).expect("ast"),
    };

    let text = to_string(&sample).expect("serialize");
    assert!(text.contains("single = (42,)"));
    assert!(text.contains("1234567890123456789012345678901234567890n"));
    let back: Primitives = from_str("prim.fln", &text).expect("round-trip");
    assert_eq!(back, sample);
    let back_spanned: Primitives = from_spanned_str("prim.fln", &text).expect("spanned round-trip");
    assert_eq!(back_spanned, sample);

    // Fixed-size array also decodes from FLN list syntax `[1, 2, 3]`.
    assert_eq!(from_str::<[u8; 3]>("arr.fln", "[1, 2, 3]"), Ok([1, 2, 3]));
    assert_eq!(
        from_spanned_str::<[u8; 3]>("arr.fln", "[1, 2, 3]"),
        Ok([1, 2, 3])
    );

    // TOML-style flat Option decoding (bare value as Some, omitted with default as None).
    let flat_src = r#"{ present = "yes"; explicit_none = None; explicit_some = Some 5 }"#;
    let decoded: FlatOpts = from_str("opt.fln", flat_src).expect("flat opts");
    assert_eq!(
        decoded,
        FlatOpts {
            present: Some("yes".to_owned()),
            missing: None,
            explicit_none: None,
            explicit_some: Some(5),
        }
    );
    let decoded_spanned: FlatOpts =
        from_spanned_str("opt.fln", flat_src).expect("flat opts spanned");
    assert_eq!(decoded_spanned, decoded);
}

#[test]
fn enums_constructors_lowercase_tagged_and_untagged() {
    #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
    enum DepSource {
        Stdlib,
        Path(String),
        Pair(i32, bool),
        Git {
            url: String,
            tag: String,
        },
        #[serde(rename = "Dep.Builtin")]
        Builtin,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
    #[serde(rename_all = "lowercase")]
    enum TargetKind {
        Node,
        Browser,
    }

    #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(untagged)]
    enum DepEntry {
        Short(String),
        Detailed { path: String, optional: bool },
    }

    #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(tag = "source_tag")]
    enum Tagged {
        Local { dir: String },
        Remote { url: String },
    }

    let cases = [
        (DepSource::Stdlib, "Stdlib"),
        (DepSource::Path("../lib".to_owned()), r#"Path "../lib""#),
        (DepSource::Pair(-3, true), "Pair (-3) true"),
        (
            DepSource::Git {
                url: "https://example.com/a.git".to_owned(),
                tag: "v1".to_owned(),
            },
            r#"Git { tag = "v1"; url = "https://example.com/a.git" }"#,
        ),
        (DepSource::Builtin, "Dep.Builtin"),
    ];

    for (item, expected_text) in cases {
        let rendered = to_string(&item).expect("serialize enum");
        assert_eq!(rendered, expected_text);
        let back: DepSource = from_str("enum.fln", &rendered).expect("decode enum");
        assert_eq!(back, item);
        let back_spanned: DepSource =
            from_spanned_str("enum.fln", &rendered).expect("decode spanned enum");
        assert_eq!(back_spanned, item);
    }

    let mut targets = BTreeMap::new();
    targets.insert(TargetKind::Node, 20_u32);
    targets.insert(TargetKind::Browser, 2024_u32);
    let targets_text = to_string(&targets).expect("enum-keyed map");
    assert_eq!(targets_text, "{ browser = 2024; node = 20 }");
    assert_eq!(
        from_str::<BTreeMap<TargetKind, u32>>("t.fln", &targets_text),
        Ok(targets.clone()),
    );
    assert_eq!(
        from_spanned_str::<BTreeMap<TargetKind, u32>>("t.fln", &targets_text),
        Ok(targets),
    );

    let short = DepEntry::Short("1.0.0".to_owned());
    let detailed = DepEntry::Detailed {
        path: "../pkg".to_owned(),
        optional: true,
    };
    assert_eq!(
        from_str::<DepEntry>("u1.fln", &to_string(&short).expect("s")),
        Ok(short)
    );
    assert_eq!(
        from_spanned_str::<DepEntry>("u2.fln", &to_string(&detailed).expect("d")),
        Ok(detailed)
    );

    let tagged = Tagged::Local {
        dir: "vendor".to_owned(),
    };
    let tagged_text = to_string(&tagged).expect("tagged");
    assert_eq!(tagged_text, r#"{ dir = "vendor"; source_tag = "Local" }"#);
    assert_eq!(from_str::<Tagged>("tag.fln", &tagged_text), Ok(tagged));
}

#[test]
fn maps_records_flatten_and_non_record_keys() {
    #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
    enum Mode {
        Fast,
        Custom { threads: u8 },
    }

    #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
    struct Extra {
        mode: Mode,
        verbose: bool,
    }

    #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
    struct Outer {
        name: String,
        #[serde(flatten)]
        extra: Extra,
    }

    let valid_map = BTreeMap::from([("alpha".to_owned(), 1_i32), ("beta".to_owned(), 2_i32)]);
    let valid_text = to_string(&valid_map).expect("valid map");
    assert_eq!(valid_text, "{ alpha = 1; beta = 2 }");
    assert_eq!(
        from_str::<BTreeMap<String, i32>>("m1.fln", &valid_text),
        Ok(valid_map),
    );

    // Kebab-case and Flick keyword map keys automatically use `Map [(k, v), ...]`.
    let special_map = BTreeMap::from([("my-pkg".to_owned(), 1_i32), ("type".to_owned(), 2_i32)]);
    let special_text = to_string(&special_map).expect("special map");
    assert_eq!(special_text, r#"Map [("my-pkg", 1), ("type", 2)]"#);
    assert_eq!(
        from_str::<BTreeMap<String, i32>>("m2.fln", &special_text),
        Ok(special_map.clone()),
    );
    assert_eq!(
        from_spanned_str::<BTreeMap<String, i32>>("m2.fln", &special_text),
        Ok(special_map),
    );

    // Non-string map keys also round-trip via `Map [(k, v), ...]`.
    let int_map = BTreeMap::from([(1_i32, "one".to_owned()), (2_i32, "two".to_owned())]);
    let int_text = to_string(&int_map).expect("int map");
    assert_eq!(int_text, r#"Map [(1, "one"), (2, "two")]"#);
    assert_eq!(
        from_str::<BTreeMap<i32, String>>("m3.fln", &int_text),
        Ok(int_map),
    );

    // `#[serde(flatten)]` renders as a flat record and handles enum fields inside.
    let outer = Outer {
        name: "app".to_owned(),
        extra: Extra {
            mode: Mode::Custom { threads: 4 },
            verbose: true,
        },
    };
    let outer_text = to_string(&outer).expect("flatten");
    assert_eq!(
        outer_text,
        r#"{ mode = Custom { threads = 4 }; name = "app"; verbose = true }"#,
    );
    assert_eq!(from_str::<Outer>("flat.fln", &outer_text), Ok(outer));
}

#[test]
fn spanned_serde_manifest_populates_spans_and_reports_exact_errors() {
    #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Server {
        host: Spanned<String>,
        port: u16,
    }

    #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Manifest {
        name: Spanned<String>,
        server: Server,
        #[serde(default)]
        tags: Vec<Spanned<String>>,
        #[serde(default)]
        deps: BTreeMap<Spanned<String>, Spanned<String>>,
    }

    let src = "\
{
  name = \"demo\"
  server = {
    host = \"localhost\"
    port = 8080
  }
  tags = [\"alpha\", \"beta\"]
  deps = {
    http = \"1.2.0\"
    json = \"0.9.0\"
  }
}";
    let manifest: Manifest = from_spanned_str("flick.fln", src).expect("spanned manifest");
    assert_eq!(manifest.name.get_ref(), "demo");
    assert_eq!(&src[manifest.name.span().range()], "\"demo\"");
    assert_eq!(&src[manifest.server.host.span().range()], "\"localhost\"");
    assert_eq!(&src[manifest.tags[1].span().range()], "\"beta\"");

    let dep_entries: Vec<(&str, &str, &str, &str)> = manifest
        .deps
        .iter()
        .map(|(k, v)| {
            (
                k.get_ref().as_str(),
                &src[k.span().range()],
                v.get_ref().as_str(),
                &src[v.span().range()],
            )
        })
        .collect();
    assert_eq!(
        dep_entries,
        vec![
            ("http", "http", "1.2.0", "\"1.2.0\""),
            ("json", "json", "0.9.0", "\"0.9.0\""),
        ]
    );

    // Pretty-printing serializes `Spanned<T>` transparently and round-trips.
    let pretty = to_string_pretty(&manifest).expect("pretty");
    let reparsed: Manifest = from_spanned_str("pretty.fln", &pretty).expect("reparse");
    assert_eq!(reparsed.name.get_ref(), "demo");
    assert_eq!(reparsed.server.port, 8080);

    // Spanned `Map [("my-pkg", "1.0")]` also preserves key and value spans.
    let map_src = r#"Map [("my-pkg", "1.0")]"#;
    let map_ast = parse_spanned("deps.fln", map_src).expect("map ast");
    let spanned_map: BTreeMap<Spanned<String>, Spanned<String>> =
        from_spanned_value(&map_ast).expect("spanned map");
    let (k, v) = spanned_map.iter().next().expect("1 entry");
    assert_eq!(&map_src[k.span().range()], "\"my-pkg\"");
    assert_eq!(&map_src[v.span().range()], "\"1.0\"");

    // Unknown field reports exact span on the offending key and full field path.
    let bad_key_src =
        "{\n  name = \"demo\"\n  server = { host = \"a\"; port = 80 }\n  bogus = 1\n}";
    let err = from_spanned_str::<Manifest>("bad_key.fln", bad_key_src)
        .expect_err("unknown field rejected");
    let Error::Decode(dec) = err else {
        panic!("expected decode error");
    };
    assert_eq!(&bad_key_src[dec.span().expect("span").range()], "bogus");
    assert_eq!(dec.path(), &[PathSegment::Field("bogus".to_owned())]);

    // Overflowing nested value reports exact value span and nested path.
    let bad_port_src =
        "{\n  name = \"demo\"\n  server = {\n    host = \"a\"\n    port = 99999\n  }\n}";
    let err = from_spanned_str::<Manifest>("bad_port.fln", bad_port_src)
        .expect_err("u16 overflow rejected");
    let Error::Decode(dec) = err else {
        panic!("expected decode error");
    };
    assert_eq!(&bad_port_src[dec.span().expect("span").range()], "99999");
    assert_eq!(
        dec.path(),
        &[
            PathSegment::Field("server".to_owned()),
            PathSegment::Field("port".to_owned()),
        ]
    );

    // Unspanned `from_value` rejects `Spanned<T>` rather than fabricating `0..0`.
    let unspanned_ast = parse_text("u.fln", src).expect("unspanned");
    let err = from_value::<Manifest>(&unspanned_ast).expect_err("spanned requires spanned input");
    assert!(err.message().contains("Spanned"));
}

#[test]
fn serialization_rejects_non_finite_floats_strict_ints_and_invalid_struct_fields() {
    #[derive(Serialize)]
    struct InvalidField {
        #[serde(rename = "schema-version")]
        schema_version: u32,
    }

    #[derive(Serialize)]
    struct KeywordField {
        #[serde(rename = "type")]
        kind: String,
    }

    #[derive(Serialize)]
    struct PlaceholderField {
        _1: i32,
    }

    assert!(to_value(&f64::NAN).is_err());
    assert!(to_string(&f64::INFINITY).is_err());
    assert!(to_string(&f32::NEG_INFINITY).is_err());

    assert!(to_string_strict(&i128::MAX, LayoutOptions::flick()).is_err());
    assert_eq!(
        to_string_strict(&u64::MAX, LayoutOptions::flick()),
        Ok(u64::MAX.to_string()),
    );

    let err = to_value(&InvalidField { schema_version: 1 }).expect_err("kebab field rejected");
    assert_eq!(
        err.path(),
        &[PathSegment::Field("schema-version".to_owned())]
    );
    assert!(err.message().contains("schema-version"));

    let err = to_value(&KeywordField {
        kind: "lib".to_owned(),
    })
    .expect_err("reserved keyword rejected");
    assert_eq!(err.path(), &[PathSegment::Field("type".to_owned())]);

    // Numbered placeholders are rejected as struct fields and fall back to `Map` in map values.
    let err = to_value(&PlaceholderField { _1: 7 }).expect_err("placeholder field rejected");
    assert_eq!(err.path(), &[PathSegment::Field("_1".to_owned())]);

    let placeholder_map = BTreeMap::from([("_1".to_owned(), 7_i32)]);
    assert_eq!(
        to_string(&placeholder_map).expect("map fallback"),
        r#"Map [("_1", 7)]"#
    );
}

#[test]
fn serde_tuple_length_span_f32_char_set_map_variant_hashmap_and_zero_copy() {
    #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
    struct Pair(i32, i32);

    #[derive(Debug, PartialEq, Eq, Deserialize)]
    #[serde(untagged)]
    enum Untagged {
        Nums(Vec<i32>),
        Text(String),
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    enum Op {
        Map(Vec<(String, i32)>),
        Other,
    }

    #[derive(Debug, Deserialize)]
    struct SmallPort {
        #[allow(dead_code)]
        port: u16,
    }

    // Exact tuple / array / tuple-struct / Span length enforcement in both unspanned and spanned.
    assert!(from_str::<(i32, i32)>("t", "(1, 2, 3)").is_err());
    assert!(from_spanned_str::<(i32, i32)>("t", "(1, 2, 3)").is_err());
    assert!(from_str::<[i32; 2]>("a", "[1, 2, 3]").is_err());
    assert!(from_spanned_str::<[i32; 2]>("a", "[1, 2, 3]").is_err());
    assert!(from_str::<Pair>("p", "Pair 1 2 3").is_err());
    assert!(from_spanned_str::<Pair>("p", "Pair 1 2 3").is_err());
    assert!(from_str::<Span>("sp", "(1, 2, 3)").is_err());
    assert!(from_spanned_str::<Span>("sp", "(1, 2, 3)").is_err());

    // f32 overflow is rejected rather than becoming `f32::INFINITY`.
    assert!(from_str::<f32>("ovf", "1e308").is_err());
    assert!(from_spanned_str::<f32>("ovf", "1e308").is_err());

    // `char` serializes to `'z'` and deserializes both `'z'` and legacy `"z"`.
    assert_eq!(to_string(&'z'), Ok("'z'".to_owned()));
    assert_eq!(from_str::<char>("c", "'z'"), Ok('z'));
    assert_eq!(from_str::<char>("c_old", r#""z""#), Ok('z'));
    assert_eq!(from_spanned_str::<char>("c", "'z'"), Ok('z'));
    assert_eq!(from_spanned_str::<char>("c_old", r#""z""#), Ok('z'));

    // `Set [...]` works through `deserialize_any` (e.g. `#[serde(untagged)]`).
    assert_eq!(
        from_str::<Untagged>("set", "Set [1, 2, 3]"),
        Ok(Untagged::Nums(vec![1, 2, 3]))
    );
    assert_eq!(
        from_spanned_str::<Untagged>("set", "Set [1, 2, 3]"),
        Ok(Untagged::Nums(vec![1, 2, 3]))
    );

    // An enum variant literally named `Map` is NOT hijacked by `Map [(k, v)]` decoding.
    let op = Op::Map(vec![("a".to_owned(), 1), ("b".to_owned(), 2)]);
    let op_str = to_string(&op).expect("serializes");
    assert_eq!(op_str, r#"Map [("a", 1), ("b", 2)]"#);
    assert_eq!(from_str::<Op>("op", &op_str), Ok(op.clone()));
    assert_eq!(from_spanned_str::<Op>("op", &op_str), Ok(op));

    // `HashMap` fallback into `Map [...]` is deterministic (sorted by rendered key).
    let mut hm: HashMap<String, i32> = HashMap::new();
    hm.insert("bad-z".to_owned(), 3);
    hm.insert("bad-a".to_owned(), 1);
    hm.insert("bad-m".to_owned(), 2);
    assert_eq!(
        to_string(&hm).expect("sorted map fallback"),
        r#"Map [("bad-a", 1), ("bad-m", 2), ("bad-z", 3)]"#
    );

    // Zero-copy `&str` deserialization from `Value` and `SpannedValue`.
    let ast = parse_text("z", r#""borrowed""#).expect("ast");
    let borrowed: &str = from_value(&ast).expect("zero-copy from Value");
    assert_eq!(borrowed, "borrowed");

    let sp_ast = parse_spanned("z", r#""borrowed""#).expect("sp_ast");
    let sp_borrowed: &str = from_spanned_value(&sp_ast).expect("zero-copy from SpannedValue");
    assert_eq!(sp_borrowed, "borrowed");

    // `SerdeError::render` formats a caret snippet when a span is present.
    let bad_src = "{ port = 99999 }";
    let err = from_spanned_str::<SmallPort>("cfg.fln", bad_src).expect_err("overflow");
    let rendered = err.render("cfg.fln", bad_src);
    assert!(rendered.contains("cfg.fln:1:10"), "got:\n{rendered}");
    assert!(rendered.contains("^^^^^"), "got:\n{rendered}");
}

#[test]
fn serde_enum_map_collision_and_skipped_tuple_variants() {
    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    enum Cmd {
        #[serde(rename = "run-now")]
        RunNow(i32),
        Map(BTreeMap<String, i32>),
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    enum TupSkip {
        Pair(i32, #[serde(skip)] i32),
        AllSkipped(#[serde(skip)] i32),
    }

    let run = Cmd::RunNow(7);
    let run_s = to_string(&run).expect("ser RunNow");
    assert_eq!(run_s, r#"Map [("run-now", 7)]"#);
    assert_eq!(from_str::<Cmd>("cmd", &run_s), Ok(run.clone()));
    assert_eq!(from_spanned_str::<Cmd>("cmd", &run_s), Ok(run));

    let map_v = Cmd::Map(BTreeMap::from([("a".to_owned(), 1)]));
    let map_s = to_string(&map_v).expect("ser Map");
    assert_eq!(from_str::<Cmd>("cmd_m", &map_s), Ok(map_v.clone()));
    assert_eq!(from_spanned_str::<Cmd>("cmd_m", &map_s), Ok(map_v));

    let pair = TupSkip::Pair(42, 0);
    let pair_s = to_string(&pair).expect("ser Pair");
    assert_eq!(pair_s, "{ pair = (42,) }");
    assert_eq!(from_str::<TupSkip>("ts", &pair_s), Ok(pair.clone()));
    assert_eq!(from_spanned_str::<TupSkip>("ts", &pair_s), Ok(pair));

    let all_skip = TupSkip::AllSkipped(0);
    let all_skip_s = to_string(&all_skip).expect("ser AllSkipped");
    assert_eq!(all_skip_s, "\"all_skipped\"");
    assert_eq!(
        from_str::<TupSkip>("ts2", &all_skip_s),
        Ok(all_skip.clone())
    );
    assert_eq!(
        from_spanned_str::<TupSkip>("ts2", &all_skip_s),
        Ok(all_skip)
    );
}

#[test]
fn serde_bigint_u128_set_span_and_non_finite_floats() {
    #[derive(Debug, PartialEq, Eq, Deserialize)]
    #[serde(untagged)]
    enum TextOrBig {
        Text(String),
        Num(BigInt),
    }

    let mid_u128 = u128::from(u64::MAX) + 1;
    let strict_u128 = to_string_strict(&mid_u128, LayoutOptions::flick()).expect("strict u128");
    assert_eq!(strict_u128, format!("{mid_u128}n"));
    assert_eq!(from_str::<u128>("u128", &strict_u128), Ok(mid_u128));
    assert_eq!(from_spanned_str::<u128>("u128", &strict_u128), Ok(mid_u128));

    let big40_src = "1234567890123456789012345678901234567890n";
    let big40 = BigInt::parse(big40_src).expect("big40");
    assert_eq!(
        from_str::<Value>("b", big40_src),
        Ok(Value::BigInt(big40.clone()))
    );
    assert_eq!(
        from_spanned_str::<Value>("b", big40_src),
        Ok(Value::BigInt(big40.clone()))
    );
    assert_eq!(
        from_str::<TextOrBig>("u", big40_src),
        Ok(TextOrBig::Num(big40.clone()))
    );
    assert_eq!(
        from_spanned_str::<TextOrBig>("u", big40_src),
        Ok(TextOrBig::Num(big40))
    );
    assert_eq!(
        from_str::<TextOrBig>("u_s", r#""12345""#),
        Ok(TextOrBig::Text("12345".to_owned()))
    );
    assert!(from_str::<String>("j", big40_src).is_err());

    let set_val = Value::constructor("Set", [Value::List(vec![Value::Int(1), Value::Int(2)])]);
    assert_eq!(
        to_value(&set_val),
        Ok(Value::List(vec![Value::Int(1), Value::Int(2)]))
    );

    assert_eq!(from_str::<Span>("sp", "(3, 9)"), Ok(Span::new(3, 9)));
    assert_eq!(
        from_spanned_str::<Span>("sp", "(3, 9)"),
        Ok(Span::new(3, 9))
    );

    let nan_val = Value::Float(fln::Float::new(f64::NAN));
    assert!(from_value::<f64>(&nan_val).is_err());
    let nan_sp = fln::SpannedValue::new(
        fln::SpannedValueKind::Float {
            value: fln::Float::new(f64::NAN),
            suffix: None,
            raw: None,
        },
        Span::new(0, 3),
    );
    assert!(from_spanned_value::<f64>(&nan_sp).is_err());
}

#[test]
fn serde_nested_spanned_keys_zero_copy_identifiers_and_error_spans() {
    use std::fmt;

    use serde::Deserializer;
    use serde::de::{Error as DeError, Visitor};

    #[derive(Debug, PartialEq, Eq)]
    struct BorrowedId<'a>(&'a str);
    impl<'de> Deserialize<'de> for BorrowedId<'de> {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = BorrowedId<'de>;
                fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str("borrowed str")
                }
                fn visit_borrowed_str<E: DeError>(self, v: &'de str) -> Result<Self::Value, E> {
                    Ok(BorrowedId(v))
                }
            }
            deserializer.deserialize_identifier(V)
        }
    }

    #[derive(Debug, Deserialize)]
    enum SimpleEnum {
        #[allow(dead_code)]
        Known(i32),
    }

    #[derive(Serialize)]
    enum BadNewtype {
        Wrap(f64),
    }

    let nested_src = "{ alpha = 1 }";
    let nested: BTreeMap<Spanned<Spanned<String>>, i32> =
        from_spanned_str("nest", nested_src).expect("nested spanned keys");
    let (k, v) = nested.into_iter().next().expect("entry");
    assert_eq!(v, 1);
    assert_eq!(k.get_ref().get_ref(), "alpha");
    assert_eq!(k.span(), k.get_ref().span());
    assert_eq!(k.span().slice(nested_src), Some("alpha"));

    let con_ast = parse_text("id", "Alpha").expect("con");
    assert_eq!(
        from_value::<BorrowedId<'_>>(&con_ast),
        Ok(BorrowedId("Alpha"))
    );
    let sp_con_ast = parse_spanned("id", "Alpha").expect("sp_con");
    assert_eq!(
        from_spanned_value::<BorrowedId<'_>>(&sp_con_ast),
        Ok(BorrowedId("Alpha"))
    );

    let bad_con_src = "App.Unknown 1";
    let bad_con_err = from_spanned_str::<SimpleEnum>("e", bad_con_src).expect_err("unknown");
    let Error::Decode(dec) = bad_con_err else {
        panic!("expected decode error");
    };
    assert_eq!(
        dec.span().and_then(|s| s.slice(bad_con_src)),
        Some("App.Unknown")
    );

    let ser_err = to_value(&BadNewtype::Wrap(f64::NAN)).expect_err("NaN rejected");
    assert_eq!(
        ser_err.path(),
        &[PathSegment::Constructor("Wrap".to_owned())]
    );
}

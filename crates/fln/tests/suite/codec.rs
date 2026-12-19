use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, LinkedList};
use std::convert::Infallible;

use fln::{
    BigInt, DecodeResult, Error, Errors, FromFln, LayoutOptions, PathSegment, RecordDecoder,
    RenderError, RenderMode, ToFln, Value, alt, arg_get, decode_text, decode_text_all,
    encode_pretty, encode_text, field_get, field_get_opt, from_fln, from_fln_all, list_get,
    mk_record, parse_text, try_encode_pretty, try_encode_text, tuple_get, with_bool,
    with_constructor, with_float, with_int, with_list, with_qualified_constructor, with_record,
    with_string, with_tuple,
};

#[derive(Debug, PartialEq, Eq)]
enum Message {
    Ping,
    Text(String),
    Envelope { id: u64, retry: Option<u8> },
}

impl ToFln for Message {
    fn to_fln(&self) -> Value {
        match self {
            Self::Ping => Value::qualified_constructor(["Net"], "Ping", []),
            Self::Text(body) => Value::qualified_constructor(["Net"], "Text", [body.to_fln()]),
            Self::Envelope { id, retry } => {
                let mut fields = vec![("id", id.to_fln())];
                if let Some(r) = retry {
                    fields.push(("retry", r.to_fln()));
                }
                Value::qualified_constructor(["Net"], "Envelope", [mk_record(fields)])
            }
        }
    }
}

impl FromFln for Message {
    fn parse_fln(value: &Value) -> DecodeResult<Self> {
        alt(
            with_qualified_constructor(&["Net"], "Ping", value, |args| {
                if args.is_empty() {
                    Ok(Self::Ping)
                } else {
                    Err(fln::DecodeError::new("`Net.Ping` takes no arguments"))
                }
            }),
            || {
                alt(
                    with_qualified_constructor(&["Net"], "Text", value, |args| {
                        Ok(Self::Text(arg_get(0, args)?))
                    }),
                    || {
                        with_qualified_constructor(&["Net"], "Envelope", value, |args| {
                            let body: Value = arg_get(0, args)?;
                            with_record(&body, |rec| {
                                Ok(Self::Envelope {
                                    id: field_get("id", rec)?,
                                    retry: field_get_opt("retry", rec)?,
                                })
                            })
                        })
                    },
                )
            },
        )
    }
}

#[test]
fn primitive_and_nested_option_result_round_trips() {
    assert_eq!(encode_text(&()), "()");
    assert_eq!(decode_text::<()>("t", "()"), Ok(()));

    assert_eq!(encode_text(&true), "true");
    assert_eq!(decode_text::<bool>("t", "false"), Ok(false));

    assert_eq!(decode_text::<i8>("t", "-128"), Ok(-128));
    assert_eq!(
        decode_text::<u64>("t", "18446744073709551615"),
        Ok(u64::MAX)
    );
    assert!(matches!(
        decode_text::<u8>("t", "256"),
        Err(Error::Decode(_))
    ));

    let big = BigInt::parse("999999999999999999999999999999999999999n").expect("valid");
    assert_eq!(decode_text::<BigInt>("t", &encode_text(&big)), Ok(big));

    assert_eq!(decode_text::<char>("t", "\"λ\""), Ok('λ'));
    assert!(matches!(
        decode_text::<char>("t", "\"ab\""),
        Err(Error::Decode(_))
    ));

    // Nested Option<Option<i32>> preserves every state cleanly.
    let cases = [None, Some(None), Some(Some(5)), Some(Some(-5))];
    for case in cases {
        let text = encode_text(&case);
        assert_eq!(decode_text::<Option<Option<i32>>>("opt", &text), Ok(case));
    }
    assert_eq!(encode_text(&Some(None::<i32>)), "Some None");
    assert_eq!(encode_text(&Some(Some(-5_i32))), "Some (Some (-5))");

    // Result<T, E>
    let ok: Result<i32, String> = Ok(42);
    let err: Result<i32, String> = Err("boom".into());
    assert_eq!(encode_text(&ok), "Ok 42");
    assert_eq!(encode_text(&err), "Err \"boom\"");
    assert_eq!(decode_text("ok", &encode_text(&ok)), Ok(ok));
    assert_eq!(decode_text("err", &encode_text(&err)), Ok(err));

    assert!(from_fln::<Infallible>(&Value::Unit).is_err());
}

#[test]
fn collections_and_tuples_round_trips() {
    let vec = vec![1_i32, 2, 3];
    assert_eq!(encode_text(&vec), "[1, 2, 3]");
    assert_eq!(decode_text::<Vec<i32>>("v", "[1, 2, 3]"), Ok(vec));

    let linked: LinkedList<i32> = [10, 20].into_iter().collect();
    assert_eq!(decode_text::<LinkedList<i32>>("ll", "[10, 20]"), Ok(linked));

    let set: BTreeSet<i32> = [1, 2, 3].into_iter().collect();
    assert_eq!(encode_text(&set), "Set [1, 2, 3]");
    assert_eq!(
        decode_text::<BTreeSet<i32>>("set", "Set [1, 2, 3]"),
        Ok(set.clone())
    );
    assert_eq!(
        decode_text::<BTreeSet<i32>>("set_list", "[1, 2, 3]"),
        Ok(set)
    );

    let hset: HashSet<String> = ["a".into(), "b".into()].into_iter().collect();
    assert_eq!(
        decode_text::<HashSet<String>>("hs", &encode_text(&hset)),
        Ok(hset)
    );

    let map: BTreeMap<i32, String> = [(1, "one".into()), (2, "two".into())].into_iter().collect();
    assert_eq!(encode_text(&map), r#"Map [(1, "one"), (2, "two")]"#);
    assert_eq!(
        decode_text::<BTreeMap<i32, String>>("m", &encode_text(&map)),
        Ok(map.clone())
    );
    assert_eq!(
        decode_text::<BTreeMap<i32, String>>("m_list", r#"[(1, "one"), (2, "two")]"#),
        Ok(map),
    );

    // String-keyed map can also decode directly from an FLN record.
    let rec_map: HashMap<String, i32> =
        decode_text("rec_map", "{ a = 1; b = 2 }").expect("record to map");
    assert_eq!(rec_map.get("a"), Some(&1));
    assert_eq!(rec_map.get("b"), Some(&2));

    let t2 = (true, 42_i64);
    let t3 = (1_i32, "a".to_owned(), false);
    let t4 = ((), 1_u8, 2.5_f64, Some(3_i16));
    assert_eq!(decode_text("t2", &encode_text(&t2)), Ok(t2));
    assert_eq!(decode_text("t3", &encode_text(&t3)), Ok(t3));
    assert_eq!(decode_text("t4", &encode_text(&t4)), Ok(t4));
}

#[test]
fn custom_adt_and_combinators() {
    let msgs = [
        Message::Ping,
        Message::Text("hello".into()),
        Message::Envelope {
            id: 99,
            retry: Some(3),
        },
        Message::Envelope {
            id: 100,
            retry: None,
        },
    ];
    for msg in msgs {
        let pretty = encode_pretty(&msg);
        assert_eq!(decode_text::<Message>("msg", &pretty), Ok(msg));
    }

    let ast = parse_text("c", r#"Pair [10, 20] (true, "hi")"#).expect("valid");
    let extracted = with_constructor("Pair", &ast, |args| {
        let list_val: Value = arg_get(0, args)?;
        let tup_val: Value = arg_get(1, args)?;
        let second_num: i32 = with_list(&list_val, |xs| list_get(1, xs))?;
        let flag: bool = with_tuple(&tup_val, |ts| tuple_get(0, ts))?;
        let text: String = with_tuple(&tup_val, |ts| tuple_get(1, ts))?;
        Ok((second_num, flag, text))
    })
    .expect("decoded");
    assert_eq!(extracted, (20, true, "hi".to_owned()));

    let err = alt(with_int(&Value::Bool(true), Ok), || {
        alt(with_float(&Value::Bool(true), |_| Ok(0)), || {
            with_string(&Value::Bool(true), |_| Ok(0))
        })
    })
    .expect_err("bool is not int/float/string");
    assert_eq!(err.expected(), &["int", "float", "string"]);
    assert!(with_bool(&Value::Bool(true), Ok).is_ok());
}

#[cfg(feature = "uuid")]
#[test]
fn uuid_codec_round_trip() {
    use uuid::Uuid;

    let id = Uuid::parse_str("550e8400-e29b-41d4-a716-446655440000").expect("valid uuid");
    let encoded = encode_text(&id);
    assert_eq!(encoded, r#"Uuid "550e8400-e29b-41d4-a716-446655440000""#);
    assert_eq!(decode_text::<Uuid>("u1", &encoded), Ok(id));
    assert_eq!(
        decode_text::<Uuid>("u2", r#""550e8400-e29b-41d4-a716-446655440000""#),
        Ok(id),
    );
}

#[cfg(feature = "chrono")]
#[test]
fn chrono_codec_round_trip() {
    use chrono::{DateTime, Utc};

    let dt = DateTime::parse_from_rfc3339("1985-04-12T23:20:50.52Z")
        .expect("valid timestamp")
        .with_timezone(&Utc);
    let encoded = encode_text(&dt);
    assert_eq!(encoded, r#"Instant "1985-04-12T23:20:50.52Z""#);
    assert_eq!(decode_text::<DateTime<Utc>>("c1", &encoded), Ok(dt));
    assert_eq!(
        decode_text::<DateTime<Utc>>("c2", r#""1985-04-12T23:20:50.52UTC""#),
        Ok(dt),
    );
}

#[test]
fn try_encode_u128_pointer_ints_and_wide_tuples() {
    assert_eq!(
        try_encode_text(&f64::NAN, RenderMode::Fln),
        Err(RenderError::NonFiniteFloat),
    );
    assert_eq!(
        try_encode_pretty(&i128::MAX, LayoutOptions::flick(), RenderMode::StrictFlick),
        Err(RenderError::IntOutOfFlickRange(i128::MAX)),
    );
    assert_eq!(
        try_encode_pretty(
            &(1_u32, true),
            LayoutOptions::flick(),
            RenderMode::StrictFlick
        ),
        Ok("(1, true)".to_owned()),
    );

    // u128 encodes as Int within i128::MAX and BigInt above i128::MAX.
    let small_u128 = 42_u128;
    assert_eq!(encode_text(&small_u128), "42");
    assert_eq!(decode_text::<u128>("u128_s", "42"), Ok(42));
    assert_eq!(decode_text::<u128>("u128_big", "42n"), Ok(42));
    let huge_u128 = u128::MAX;
    let huge_text = encode_text(&huge_u128);
    assert!(huge_text.ends_with('n'));
    assert_eq!(decode_text::<u128>("u128_max", &huge_text), Ok(huge_u128));
    assert!(decode_text::<u128>("u128_neg", "-1").is_err());

    // isize / usize
    let ptr_pair = (-12_isize, 99_usize);
    assert_eq!(
        decode_text::<(isize, usize)>("ptr", &encode_text(&ptr_pair)),
        Ok(ptr_pair),
    );

    // Tuples up to arity 12.
    let t5 = (1_i32, 2_i32, 3_i32, 4_i32, 5_i32);
    assert_eq!(decode_text("t5", &encode_text(&t5)), Ok(t5));
    let t12 = (
        1_u8, 2_u8, 3_u8, 4_u8, 5_u8, 6_u8, 7_u8, 8_u8, 9_u8, 10_u8, 11_u8, 12_u8,
    );
    assert_eq!(decode_text("t12", &encode_text(&t12)), Ok(t12));
}

#[test]
fn unspanned_error_paths_and_multi_error_collection() {
    let vec_err = decode_text::<Vec<u8>>("v", "[1, 999, 2]").expect_err("overflow");
    let Error::Decode(d) = vec_err else {
        panic!("expected decode error");
    };
    assert_eq!(d.path(), &[PathSegment::Index(1)]);

    let tup_err = decode_text::<(bool, u8, String)>("t", "(true, 300, \"ok\")").expect_err("err");
    let Error::Decode(d) = tup_err else {
        panic!("expected decode error");
    };
    assert_eq!(d.path(), &[PathSegment::Index(1)]);

    let opt_err = decode_text::<Option<u8>>("o", "Some 999").expect_err("err");
    let Error::Decode(d) = opt_err else {
        panic!("expected decode error");
    };
    assert_eq!(d.path(), &[PathSegment::Arg(0)]);

    let map_err =
        decode_text::<BTreeMap<String, u8>>("m", "{ ok = 1; bad = 500 }").expect_err("err");
    let Error::Decode(d) = map_err else {
        panic!("expected decode error");
    };
    assert_eq!(d.path(), &[PathSegment::Field("bad".to_owned())]);

    // Multi-error collection across lists, tuples, maps, and RecordDecoder::finish_all.
    let all_vec = decode_text_all::<Vec<u8>>("v", "[1, 300, 2, 400]").expect_err("2 errs");
    let Errors::Decode(errs) = all_vec else {
        panic!("expected decode errors");
    };
    assert_eq!(errs.len(), 2);
    assert_eq!(errs.errors()[0].path(), &[PathSegment::Index(1)]);
    assert_eq!(errs.errors()[1].path(), &[PathSegment::Index(3)]);

    let all_tup =
        from_fln_all::<(u8, bool, u8)>(&parse_text("t", "(300, 1, 400)").expect("parses"))
            .expect_err("3 errs");
    assert_eq!(all_tup.len(), 3);
    assert_eq!(all_tup.errors()[0].path(), &[PathSegment::Index(0)]);
    assert_eq!(all_tup.errors()[1].path(), &[PathSegment::Index(1)]);
    assert_eq!(all_tup.errors()[2].path(), &[PathSegment::Index(2)]);

    let all_map = decode_text_all::<BTreeMap<String, u8>>("m", "{ a = 300; b = 1; c = 400 }")
        .expect_err("2 map errs");
    let Errors::Decode(errs) = all_map else {
        panic!("expected decode errors");
    };
    assert_eq!(errs.len(), 2);
    assert_eq!(
        errs.errors()[0].path(),
        &[PathSegment::Field("a".to_owned())]
    );
    assert_eq!(
        errs.errors()[1].path(),
        &[PathSegment::Field("c".to_owned())]
    );

    let rec_ast = parse_text("r", "{ a = 1; x = 2; y = 3 }").expect("parses");
    let Value::Record(ref rec) = rec_ast else {
        panic!("expected record");
    };
    let mut dec = RecordDecoder::new(rec);
    let _a: u32 = dec.field("a").expect("a");
    let unknown = dec.finish_all(Vec::new()).expect_err("2 unknown");
    assert_eq!(unknown.len(), 2);
}

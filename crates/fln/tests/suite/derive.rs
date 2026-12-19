#![cfg(feature = "macros")]
#![deny(unused_mut, unused_variables)]

use std::collections::BTreeMap;

use fln::{
    Errors, FromFln, FromSpannedFln, Spanned, ToFln, Value, decode_spanned, decode_spanned_all,
    decode_text, decode_text_all, encode_text,
};

#[test]
fn flatten_option_struct_and_multiple_flattens_round_trip() {
    #[derive(Debug, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    struct Net {
        host: String,
        port: u16,
    }

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    struct Tls {
        cert: String,
        key: String,
    }

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    #[fln(deny_unknown_fields)]
    struct Server {
        name: String,
        #[fln(flatten)]
        net: Net,
        #[fln(flatten)]
        tls: Option<Tls>,
    }

    let plain = Server {
        name: "api".to_owned(),
        net: Net {
            host: "127.0.0.1".to_owned(),
            port: 8080,
        },
        tls: None,
    };
    let encoded_plain = encode_text(&plain);
    assert_eq!(
        encoded_plain,
        r#"{ host = "127.0.0.1"; name = "api"; port = 8080 }"#
    );
    assert_eq!(decode_text::<Server>("plain", &encoded_plain), Ok(plain));
    assert_eq!(
        decode_spanned::<Server>("plain", &encoded_plain),
        Ok(Server {
            name: "api".to_owned(),
            net: Net {
                host: "127.0.0.1".to_owned(),
                port: 8080,
            },
            tls: None,
        })
    );

    let with_tls = Server {
        name: "secure".to_owned(),
        net: Net {
            host: "0.0.0.0".to_owned(),
            port: 443,
        },
        tls: Some(Tls {
            cert: "/etc/cert.pem".to_owned(),
            key: "/etc/key.pem".to_owned(),
        }),
    };
    let encoded_tls = encode_text(&with_tls);
    assert_eq!(
        decode_text::<Server>("tls", &encoded_tls),
        Ok(Server {
            name: "secure".to_owned(),
            net: Net {
                host: "0.0.0.0".to_owned(),
                port: 443,
            },
            tls: Some(Tls {
                cert: "/etc/cert.pem".to_owned(),
                key: "/etc/key.pem".to_owned(),
            }),
        })
    );
    assert_eq!(decode_spanned::<Server>("tls", &encoded_tls), Ok(with_tls));

    // Partial TLS fields must error rather than silently becoming `None`.
    let partial_tls = r#"{ name = "s"; host = "h"; port = 443; cert = "/c" }"#;
    assert!(decode_text::<Server>("partial", partial_tls).is_err());
    assert!(decode_spanned::<Server>("partial", partial_tls).is_err());
    assert!(decode_text_all::<Server>("partial", partial_tls).is_err());
    assert!(decode_spanned_all::<Server>("partial", partial_tls).is_err());

    // Unknown field is rejected even with multiple `flatten` fields.
    let unknown_src = r#"{ name = "s"; host = "h"; port = 80; bogus = true }"#;
    let err = decode_spanned::<Server>("unk", unknown_src).expect_err("unknown field");
    assert!(err.to_string().contains("bogus"));

    let all_err = decode_spanned_all::<Server>("unk", unknown_src).expect_err("unknown field");
    let Errors::Decode(errs) = all_err else {
        panic!("expected decode errors");
    };
    assert_eq!(errs.len(), 1);
    assert!(errs.errors()[0].message().contains("bogus"));
}

#[test]
fn flatten_struct_plus_catch_all_map_and_nested_flatten() {
    #[derive(Debug, Clone, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    struct Meta {
        owner: String,
    }

    #[derive(Debug, Clone, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    struct Item {
        id: u32,
        #[fln(flatten)]
        meta: Meta,
        #[fln(flatten)]
        extras: BTreeMap<String, Value>,
    }

    let item = Item {
        id: 7,
        meta: Meta {
            owner: "ops".to_owned(),
        },
        extras: BTreeMap::from([
            ("env".to_owned(), Value::String("prod".to_owned())),
            ("retries".to_owned(), Value::Int(3)),
        ]),
    };
    let text = encode_text(&item);
    assert_eq!(decode_text::<Item>("item", &text), Ok(item.clone()));
    assert_eq!(decode_spanned::<Item>("item", &text), Ok(item));
}

#[test]
fn empty_and_all_skipped_structs_compile_without_unused_mut() {
    #[derive(Debug, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    struct Empty {}

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    struct AllSkipped {
        #[fln(skip)]
        counter: u32,
    }

    assert_eq!(encode_text(&Empty {}), "{}");
    assert_eq!(decode_text::<Empty>("e", "{}"), Ok(Empty {}));
    assert_eq!(decode_spanned::<Empty>("e", "{}"), Ok(Empty {}));

    let skipped = AllSkipped { counter: 42 };
    assert_eq!(encode_text(&skipped), "{}");
    assert_eq!(
        decode_text::<AllSkipped>("s", "{}"),
        Ok(AllSkipped { counter: 0 })
    );
    assert_eq!(
        decode_spanned::<AllSkipped>("s", "{}"),
        Ok(AllSkipped { counter: 0 })
    );
}

#[test]
fn enum_struct_variant_hygienic_bindings_avoid_fields_and_skip_if_collisions() {
    fn check_empty(s: &str) -> bool {
        s.is_empty()
    }

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    enum Msg {
        Payload {
            __fields: String,
            #[fln(default, skip_if = "check_empty")]
            check_empty: String,
        },
    }

    let full = Msg::Payload {
        __fields: "ok".to_owned(),
        check_empty: "nonempty".to_owned(),
    };
    let encoded = encode_text(&full);
    assert_eq!(
        encoded,
        r#"Payload { __fields = "ok"; check_empty = "nonempty" }"#
    );
    assert_eq!(decode_text::<Msg>("full", &encoded), Ok(full));

    let skipped = Msg::Payload {
        __fields: "ok".to_owned(),
        check_empty: String::new(),
    };
    let encoded_skipped = encode_text(&skipped);
    assert_eq!(encoded_skipped, r#"Payload { __fields = "ok" }"#);
    assert_eq!(
        decode_spanned::<Msg>("skipped", &encoded_skipped),
        Ok(skipped)
    );
}

#[test]
fn generic_default_skip_and_flatten_bounds() {
    #[derive(Debug, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    struct Wrapper<T, S, F> {
        #[fln(default)]
        value: T,
        #[fln(skip)]
        state: S,
        #[fln(flatten)]
        extra: F,
    }

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    struct Tag {
        tag: String,
    }

    let decoded: Wrapper<u32, String, Tag> =
        decode_text("w", r#"{ tag = "v1" }"#).expect("generic defaults + flatten");
    assert_eq!(
        decoded,
        Wrapper {
            value: 0,
            state: String::new(),
            extra: Tag {
                tag: "v1".to_owned(),
            },
        }
    );

    let spanned: Wrapper<u32, String, Option<Tag>> =
        decode_spanned("w2", "{ value = 9 }").expect("generic option flatten");
    assert_eq!(
        spanned,
        Wrapper {
            value: 9,
            state: String::new(),
            extra: None,
        }
    );
}

#[test]
fn recursive_box_adt_and_spanned_to_fln_symmetry() {
    #[derive(Debug, Clone, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    enum Expr {
        Lit(i64),
        Add(Box<Expr>, Box<Expr>),
    }

    #[derive(Debug, PartialEq, Eq, ToFln, FromSpannedFln)]
    struct SpannedConfig {
        host: Spanned<String>,
        port: Spanned<u16>,
    }

    let expr = Expr::Add(Box::new(Expr::Lit(2)), Box::new(Expr::Lit(3)));
    let encoded = encode_text(&expr);
    assert_eq!(encoded, "Add (Lit 2) (Lit 3)");
    assert_eq!(decode_text::<Expr>("expr", &encoded), Ok(expr.clone()));
    assert_eq!(decode_spanned::<Expr>("expr", &encoded), Ok(expr));

    let src = r#"{ host = "localhost"; port = 8080 }"#;
    let parsed: SpannedConfig = decode_spanned("cfg", src).expect("spanned decode");
    assert_eq!(parsed.host.get_ref(), "localhost");
    assert_eq!(*parsed.port.get_ref(), 8080);
    assert_eq!(encode_text(&parsed), src);
}

#[test]
fn raw_identifiers_case_rules_and_multi_alias_collisions() {
    #[derive(Debug, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    struct RawFields {
        r#struct: String,
        #[fln(rename = "category")]
        r#type: u32,
    }

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln)]
    #[fln(rename_all = "snake_case")]
    #[allow(non_snake_case)]
    struct Acronyms {
        HTTPServer: String,
    }

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln)]
    #[fln(rename_all = "camelCase")]
    struct LeadingUnderscore {
        _foo_bar: u32,
    }

    #[derive(Debug, PartialEq, Eq, FromFln, FromSpannedFln)]
    #[fln(deny_unknown_fields)]
    struct Aliased {
        #[fln(alias = "addr", alias = "hostname")]
        host: String,
    }

    let rf = RawFields {
        r#struct: "box".to_owned(),
        r#type: 5,
    };
    let text = encode_text(&rf);
    assert_eq!(text, r#"{ category = 5; struct = "box" }"#);
    assert_eq!(decode_text::<RawFields>("rf", &text), Ok(rf));

    assert_eq!(
        encode_text(&Acronyms {
            HTTPServer: "ok".to_owned(),
        }),
        r#"{ http_server = "ok" }"#
    );

    assert_eq!(
        encode_text(&LeadingUnderscore { _foo_bar: 1 }),
        "{ _fooBar = 1 }"
    );

    // 3+ alias collision under `parse_fln_all` + `deny_unknown_fields` reports duplicate errors
    // and does NOT also report the colliding aliases as unknown fields.
    let src = r#"{ host = "a"; addr = "b"; hostname = "c" }"#;
    let err = decode_spanned_all::<Aliased>("dup", src).expect_err("duplicate aliases");
    let Errors::Decode(errs) = err else {
        panic!("expected decode errors");
    };
    assert_eq!(errs.len(), 1, "got: {errs:?}");
    assert!(
        errs.errors()[0].message().contains("duplicate field"),
        "unexpected non-duplicate error: {errs:?}"
    );
}

#[test]
fn derive_unqualified_constructors_with_collect_all() {
    use fln::{FromFln, FromSpannedFln, ToFln, decode_spanned_all, decode_text_all};

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    struct Point(i32, i32);

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    struct Marker;

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    #[fln(constructor = "User")]
    struct NamedCon {
        id: u32,
        name: String,
    }

    assert_eq!(
        decode_text_all::<Point>("pt", "Point 3 4").expect("pt"),
        Point(3, 4)
    );
    assert_eq!(
        decode_spanned_all::<Point>("pt", "Point 3 4").expect("pt sp"),
        Point(3, 4)
    );
    assert_eq!(
        decode_text_all::<Marker>("m", "Marker").expect("marker"),
        Marker
    );
    assert_eq!(
        decode_spanned_all::<Marker>("m", "Marker").expect("marker sp"),
        Marker
    );
    let user = NamedCon {
        id: 1,
        name: "Ada".to_owned(),
    };
    assert_eq!(
        decode_text_all::<NamedCon>("u", &encode_text(&user)).expect("u"),
        user
    );
    assert_eq!(
        decode_spanned_all::<NamedCon>("u", &encode_text(&user)).expect("u sp"),
        user
    );
}

#[test]
fn derive_flatten_ordering_overlap_and_optional_strict() {
    use std::collections::BTreeMap;

    use fln::{FromFln, FromSpannedFln, ToFln, Value, decode_spanned_all};

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    struct Inner {
        port: u16,
    }

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    struct CatchAllFirst {
        #[fln(flatten)]
        extra: BTreeMap<String, Value>,
        #[fln(flatten)]
        inner: Inner,
    }

    #[derive(Debug, PartialEq, Eq, FromFln, FromSpannedFln)]
    struct OuterOverlap {
        port: u16,
        #[fln(flatten)]
        inner: Option<Inner>,
    }

    #[derive(Debug, PartialEq, Eq, FromFln, FromSpannedFln)]
    #[fln(deny_unknown_fields)]
    struct StrictTls {
        cert: String,
    }

    #[derive(Debug, PartialEq, Eq, FromFln, FromSpannedFln)]
    struct LooseServer {
        host: String,
        #[fln(flatten)]
        tls: Option<StrictTls>,
    }

    let caf_src = r#"{ port = 8080; env = "prod" }"#;
    let caf: CatchAllFirst = decode_text("caf", caf_src).expect("catch-all first");
    assert_eq!(caf.inner.port, 8080);
    assert_eq!(caf.extra.len(), 1);
    assert_eq!(
        caf.extra.get("env"),
        Some(&Value::String("prod".to_owned()))
    );
    let caf_sp: CatchAllFirst = decode_spanned("caf", caf_src).expect("spanned catch-all first");
    assert_eq!(caf_sp, caf);

    let ov: OuterOverlap = decode_text("ov", "{ port = 8080 }").expect("outer wins");
    assert_eq!(ov.port, 8080);
    assert_eq!(ov.inner, None);
    let ov_sp: OuterOverlap = decode_spanned("ov", "{ port = 8080 }").expect("spanned outer wins");
    assert_eq!(ov_sp, ov);

    let loose: LooseServer = decode_text("ls", r#"{ host = "localhost"; debug = true }"#)
        .expect("absent Option<Strict>");
    assert_eq!(loose.tls, None);
    let loose_sp: LooseServer = decode_spanned("ls", r#"{ host = "localhost"; debug = true }"#)
        .expect("spanned absent Option<Strict>");
    assert_eq!(loose_sp, loose);

    assert!(
        decode_text::<LooseServer>(
            "ls_strict",
            r#"{ host = "localhost"; cert = "a.pem"; debug = true }"#
        )
        .is_err()
    );
    assert!(
        decode_spanned_all::<LooseServer>(
            "ls_strict_all",
            r#"{ host = "localhost"; cert = "a.pem"; debug = true }"#
        )
        .is_err()
    );
}

#[test]
fn derive_hygiene_generics_spanned_with_and_case_regressions() {
    use std::borrow::Cow;
    use std::marker::PhantomData;

    use fln::{Error, FromFln, FromSpannedFln, Span, ToFln};

    fn value() -> u32 {
        77
    }

    trait HasAssoc {
        type Assoc;
    }

    #[derive(Debug, PartialEq, Eq)]
    struct NoCodec;
    impl HasAssoc for NoCodec {
        type Assoc = u32;
    }

    #[derive(Debug, PartialEq, Eq, FromFln, FromSpannedFln)]
    struct DefaultValueFn {
        #[fln(default = "value")]
        n: u32,
    }

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    struct Packet<const N: usize> {
        #[fln(default)]
        bytes: [u8; N],
    }

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    struct AssocHolder<T: HasAssoc> {
        item: T::Assoc,
        marker: PhantomData<T>,
    }

    #[derive(ToFln, FromFln, FromSpannedFln)]
    struct CowWrap<'a, T: ?Sized + ToOwned> {
        val: Cow<'a, T>,
    }

    mod spanless_with {
        use fln::{DecodeError, DecodeResult, SpannedValue};
        pub fn parse_spanned_fln(_v: &SpannedValue) -> DecodeResult<u32> {
            Err(DecodeError::new("bad transparent"))
        }
    }

    #[derive(Debug, FromSpannedFln)]
    #[fln(transparent)]
    struct TransWith(
        #[fln(with = "spanless_with")]
        #[allow(dead_code)]
        u32,
    );

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln)]
    #[fln(rename_all = "camelCase")]
    struct TrailingUnderscore {
        type_: u32,
    }

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln)]
    #[fln(rename_all = "PascalCase")]
    struct LeadingDigitUnderscore {
        _1_value: u32,
    }

    assert_eq!(
        decode_text::<DefaultValueFn>("dv", "{}"),
        Ok(DefaultValueFn { n: 77 })
    );
    assert_eq!(
        decode_spanned::<DefaultValueFn>("dv", "{}"),
        Ok(DefaultValueFn { n: 77 })
    );

    assert_eq!(
        decode_text::<Packet<4>>("pkt", "{}"),
        Ok(Packet { bytes: [0; 4] })
    );
    assert_eq!(
        decode_spanned::<Packet<4>>("pkt", "{ bytes = [1, 2, 3, 4] }"),
        Ok(Packet {
            bytes: [1, 2, 3, 4],
        })
    );

    let ah = AssocHolder::<NoCodec> {
        item: 9,
        marker: PhantomData,
    };
    let ah_s = encode_text(&ah);
    assert_eq!(decode_text::<AssocHolder<NoCodec>>("ah", &ah_s), Ok(ah));

    let cw: CowWrap<'_, str> = decode_text("cw", r#"{ val = "hi" }"#).expect("cow");
    assert_eq!(cw.val, "hi");
    assert_eq!(encode_text(&cw), r#"{ val = "hi" }"#);

    let tw_err = decode_spanned::<TransWith>("tw", "12345").expect_err("err");
    let Error::Decode(dec) = tw_err else {
        panic!("expected decode error");
    };
    assert_eq!(dec.span(), Some(Span::new(0, 5)));

    assert_eq!(
        encode_text(&TrailingUnderscore { type_: 5 }),
        "{ type_ = 5 }"
    );
    assert_eq!(
        encode_text(&LeadingDigitUnderscore { _1_value: 8 }),
        "{ _1Value = 8 }"
    );
}

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::num::NonZeroU16;

use fln::{
    DecodeError, Error, Errors, Float, PathSegment, Span, Spanned, SpannedRecordDecoder,
    SpannedValue, decode_spanned, decode_spanned_all, decode_text, encode_text, parse_spanned,
    parse_text, with_record_exact, with_spanned_record_exact,
};

#[test]
fn single_tuple_codec_round_trip() {
    let single = (42_i32,);
    let text = encode_text(&single);
    assert_eq!(text, "(42,)");
    assert_eq!(decode_text::<(i32,)>("t", &text), Ok(single));
    assert_eq!(decode_spanned::<(i32,)>("t", &text), Ok(single));
}

#[test]
fn record_decoder_rejects_unknown_fields_and_tracks_paths() {
    let ast = parse_text(
        "cfg",
        r#"{ host = "localhost"; port = 8080; extra = true }"#,
    )
    .expect("ok");
    let err = with_record_exact(&ast, |dec| {
        let host: String = dec.field("host")?;
        let port: u16 = dec.field("port")?;
        Ok((host, port))
    })
    .expect_err("unknown field rejected");
    assert!(err.message().contains("extra"));
    assert_eq!(err.path(), &[PathSegment::Field("extra".to_owned())]);
    assert_eq!(err.to_string(), "at extra: unknown record field `extra`",);
}

#[test]
fn spanned_record_decoder_reports_exact_key_and_value_spans() {
    let src = "{\n  name = \"demo\"\n  port = 99999\n  typo = true\n}";
    let ast = parse_spanned("manifest.fln", src).expect("parses");

    let port_err = with_spanned_record_exact(&ast, |dec| {
        let _name: Spanned<String> = dec.field("name")?;
        let _port: Spanned<u16> = dec.field("port")?;
        Ok(())
    })
    .expect_err("port overflows u16");
    let span = port_err.span().expect("error has span");
    assert_eq!(&src[span.range()], "99999");
    assert_eq!(port_err.path(), &[PathSegment::Field("port".to_owned())]);

    let unknown_err = with_spanned_record_exact(&ast, |dec| {
        let _name: Spanned<String> = dec.field("name")?;
        let _port: Spanned<u32> = dec.field("port")?;
        Ok(())
    })
    .expect_err("unknown field rejected with key span");
    let span = unknown_err.span().expect("unknown key span");
    assert_eq!(&src[span.range()], "typo");
    assert_eq!(unknown_err.path(), &[PathSegment::Field("typo".to_owned())]);

    // Multi-error accumulation via `finish_all`.
    let fln::SpannedValueKind::Record(fields) = &ast.kind else {
        panic!("expected record");
    };
    let mut dec = SpannedRecordDecoder::new(fields, ast.span);
    let mut errs = Vec::<DecodeError>::new();
    if let Err(e) = dec.field::<u16>("port") {
        errs.push(e);
    }
    let _ = dec.field::<String>("name");
    let many = dec.finish_all(errs).expect_err("2 errors");
    assert_eq!(many.len(), 2);
    assert_eq!(&src[many.errors()[0].span().expect("s0").range()], "99999");
    assert_eq!(&src[many.errors()[1].span().expect("s1").range()], "typo");
}

#[test]
fn spanned_record_decodes_into_spanned_key_map() {
    let src = "{\n  alpha = \"1.0\"\n  beta = \"2.0\"\n}";
    let map: BTreeMap<Spanned<String>, Spanned<String>> =
        decode_spanned("abi.fln", src).expect("spanned map");
    let entries: Vec<(&str, &str, &str, &str)> = map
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
        entries,
        vec![
            ("alpha", "alpha", "1.0", "\"1.0\""),
            ("beta", "beta", "2.0", "\"2.0\""),
        ]
    );
}

#[cfg(feature = "macros")]
#[test]
fn derive_to_from_and_spanned_manifest_like_schema() {
    use fln::{Error, FromFln, FromSpannedFln, ToFln, encode_pretty};

    fn default_src_dir() -> String {
        "src".to_owned()
    }

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln)]
    #[fln(module = "Dep", deny_unknown_fields)]
    enum DepSource {
        Path(String),
        Git {
            url: String,
            tag: String,
            #[fln(default, skip_if = "Option::is_none")]
            subdir: Option<String>,
        },
        #[fln(rename = "Builtin")]
        Stdlib,
    }

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln)]
    #[fln(module = "Flick", constructor = "Manifest", deny_unknown_fields)]
    struct Manifest {
        #[fln(rename = "schema_version")]
        version: u32,
        #[fln(default = "default_src_dir")]
        source_dir: String,
        deps: BTreeMap<String, DepSource>,
    }

    #[derive(Debug, PartialEq, Eq, FromSpannedFln)]
    #[fln(deny_unknown_fields, rename_all = "camelCase")]
    struct SpannedHost {
        host_name: Spanned<String>,
        #[fln(default)]
        tags: Vec<Spanned<String>>,
    }

    let manifest = Manifest {
        version: 1,
        source_dir: "src".to_owned(),
        deps: BTreeMap::from([
            ("local".to_owned(), DepSource::Path("../lib".to_owned())),
            (
                "http".to_owned(),
                DepSource::Git {
                    url: "https://example.com/http.git".to_owned(),
                    tag: "v0.1.0".to_owned(),
                    subdir: None,
                },
            ),
            ("std".to_owned(), DepSource::Stdlib),
        ]),
    };
    let rendered = encode_pretty(&manifest);
    let round_tripped: Manifest = decode_text("flick.fln", &rendered).expect("round-trip");
    assert_eq!(round_tripped, manifest);

    // Default field omitted on input uses default_src_dir.
    let minimal = "Flick.Manifest { schema_version = 1; deps = {} }";
    let decoded: Manifest = decode_text("min.fln", minimal).expect("minimal");
    assert_eq!(decoded.source_dir, "src");

    // Unknown field is rejected by #[fln(deny_unknown_fields)].
    let unknown = "Flick.Manifest { schema_version = 1; deps = {}; bogus = 1 }";
    let err = decode_text::<Manifest>("bad.fln", unknown).expect_err("unknown rejected");
    assert!(matches!(err, Error::Decode(ref d) if d.message().contains("bogus")));

    // Spanned derive captures exact Spanned<T> field spans.
    let host_src = "{\n  hostName = \"node\"\n  tags = [\"js\", \"esm\"]\n}";
    let host: SpannedHost = decode_spanned("host.fln", host_src).expect("spanned host");
    assert_eq!(host.host_name.get_ref(), "node");
    assert_eq!(&host_src[host.host_name.span().range()], "\"node\"");
    assert_eq!(&host_src[host.tags[1].span().range()], "\"esm\"");

    let bad_host = "{\n  hostName = \"node\"\n  extraKey = 1\n}";
    let err = decode_spanned::<SpannedHost>("host.fln", bad_host).expect_err("unknown field");
    let Error::Decode(dec_err) = err else {
        panic!("expected decode error");
    };
    assert_eq!(&bad_host[dec_err.span().expect("span").range()], "extraKey");
}

#[cfg(feature = "macros")]
#[test]
fn derive_flatten_and_skip_serializing_if_support_structs_maps_and_spans() {
    use fln::{Error, FromFln, FromSpannedFln, ToFln};

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    #[fln(deny_unknown_fields)]
    struct NetConfig {
        port: u16,
        #[fln(default, skip_serializing_if = "Option::is_none")]
        bind: Option<String>,
    }

    // Flattened field intentionally declared BEFORE a direct field.
    #[derive(Debug, PartialEq, Eq, ToFln, FromFln)]
    struct Service {
        #[fln(flatten)]
        net: NetConfig,
        name: String,
    }

    #[derive(Debug, PartialEq, Eq, FromSpannedFln)]
    #[fln(deny_unknown_fields)]
    struct SpannedNet {
        port: Spanned<u16>,
    }

    #[derive(Debug, PartialEq, Eq, FromSpannedFln)]
    struct SpannedService {
        #[fln(flatten)]
        net: SpannedNet,
        name: Spanned<String>,
    }

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln)]
    struct WithExtras {
        id: u32,
        #[fln(flatten)]
        extras: BTreeMap<String, String>,
    }

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln)]
    enum Command {
        Serve {
            #[fln(flatten)]
            net: NetConfig,
            workers: u8,
        },
    }

    let svc = Service {
        net: NetConfig {
            port: 8080,
            bind: None,
        },
        name: "api".to_owned(),
    };
    let encoded = encode_text(&svc);
    assert_eq!(encoded, r#"{ name = "api"; port = 8080 }"#);
    assert_eq!(decode_text::<Service>("svc.fln", &encoded), Ok(svc));

    // Spanned flatten preserves exact spans inside both outer and flattened structs,
    // and inner `deny_unknown_fields` rejects extra keys with exact key spans.
    let spanned_src = "{\n  name = \"edge\"\n  port = 443\n}";
    let parsed: SpannedService = decode_spanned("svc.fln", spanned_src).expect("spanned flatten");
    assert_eq!(parsed.name.get_ref(), "edge");
    assert_eq!(&spanned_src[parsed.name.span().range()], "\"edge\"");
    assert_eq!(*parsed.net.port.get_ref(), 443);
    assert_eq!(&spanned_src[parsed.net.port.span().range()], "443");

    let bad_src = "{\n  name = \"edge\"\n  port = 443\n  bogus = true\n}";
    let err = decode_spanned::<SpannedService>("bad.fln", bad_src).expect_err("unknown field");
    let Error::Decode(dec_err) = err else {
        panic!("expected decode error");
    };
    assert_eq!(&bad_src[dec_err.span().expect("span").range()], "bogus");
    assert_eq!(dec_err.path(), &[PathSegment::Field("bogus".to_owned())]);

    // Flattening a `BTreeMap<String, String>` captures all remaining record fields.
    let with_extras = WithExtras {
        id: 7,
        extras: BTreeMap::from([
            ("env".to_owned(), "prod".to_owned()),
            ("region".to_owned(), "eu".to_owned()),
        ]),
    };
    let extras_text = encode_text(&with_extras);
    assert_eq!(extras_text, r#"{ env = "prod"; id = 7; region = "eu" }"#,);
    assert_eq!(
        decode_text::<WithExtras>("extras.fln", &extras_text),
        Ok(with_extras),
    );

    // Flattening also works inside enum struct variants.
    let cmd = Command::Serve {
        net: NetConfig {
            port: 3000,
            bind: Some("0.0.0.0".to_owned()),
        },
        workers: 4,
    };
    let cmd_text = encode_text(&cmd);
    assert_eq!(
        cmd_text,
        r#"Serve { bind = Some "0.0.0.0"; port = 3000; workers = 4 }"#,
    );
    assert_eq!(decode_text::<Command>("cmd.fln", &cmd_text), Ok(cmd));
}

#[test]
fn spanned_u128_pointer_ints_and_wide_tuples() {
    let huge = u128::MAX;
    let encoded = encode_text(&huge);
    assert_eq!(decode_spanned::<u128>("u128.fln", &encoded), Ok(huge));
    assert_eq!(decode_spanned::<u128>("u128_i.fln", "99"), Ok(99));
    assert_eq!(decode_spanned::<isize>("i.fln", "-42"), Ok(-42));
    assert_eq!(decode_spanned::<usize>("u.fln", "42"), Ok(42));

    let t6 = (1_u8, 2_u8, 3_u8, 4_u8, 5_u8, 6_u8);
    assert_eq!(decode_spanned("t6.fln", &encode_text(&t6)), Ok(t6));

    let err = decode_spanned_all::<(u8, u8, u8, u8, u8)>("t5.fln", "(1, 300, 3, 400, 5)")
        .expect_err("2 errs");
    let Errors::Decode(errs) = err else {
        panic!("expected decode errors");
    };
    assert_eq!(errs.len(), 2);
    assert_eq!(errs.errors()[0].path(), &[PathSegment::Index(1)]);
    assert_eq!(errs.errors()[1].path(), &[PathSegment::Index(3)]);
}

#[cfg(feature = "macros")]
mod hex_u32 {
    use fln::{DecodeError, DecodeResult, SpannedValue, Value};

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "#[fln(with)] codecs take &T matching ToFln::to_fln(&self)"
    )]
    pub fn to_fln(value: &u32) -> Value {
        Value::String(format!("{value:x}"))
    }

    pub fn parse_fln(value: &Value) -> DecodeResult<u32> {
        fln::with_string(value, |s| {
            u32::from_str_radix(s, 16)
                .map_err(|_| DecodeError::new(format!("invalid hex u32 `{s}`")))
        })
    }

    pub fn parse_spanned_fln(value: &SpannedValue) -> DecodeResult<u32> {
        fln::from_unspanned(value).and_then(|s: String| {
            u32::from_str_radix(&s, 16).map_err(|_| {
                DecodeError::new(format!("invalid hex u32 `{s}`")).with_span(value.span)
            })
        })
    }
}

#[cfg(feature = "macros")]
fn default_computed() -> u32 {
    99
}

#[cfg(feature = "macros")]
#[test]
fn derive_generics_transparent_skip_and_crate_path() {
    use std::marker::PhantomData;

    use fln as my_fln;
    use fln::{FromFln, FromSpannedFln, ToFln};

    // Type parameter `M` does NOT implement ToFln/FromFln; skipped fields do not require bounds.
    struct MarkerOnly;

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    #[fln(crate = "my_fln")]
    struct Wrapper<T, M> {
        value: T,
        #[fln(skip)]
        _marker: PhantomData<M>,
    }

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    enum Either<L, R> {
        #[fln(alias = "First")]
        Left(L),
        #[fln(alias = "Second")]
        Right(R),
    }

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    #[fln(transparent)]
    struct Id<T>(u64, #[fln(skip)] PhantomData<T>);

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    #[fln(transparent)]
    struct HexColor {
        #[fln(with = "hex_u32")]
        rgb: u32,
        #[fln(skip, default = "default_computed")]
        cached: u32,
    }

    let wrapped = Wrapper::<u32, MarkerOnly> {
        value: 7,
        _marker: PhantomData,
    };
    let wrapped_txt = encode_text(&wrapped);
    assert_eq!(wrapped_txt, "{ value = 7 }");
    let decoded_w: Wrapper<u32, MarkerOnly> = decode_text("w.fln", &wrapped_txt).expect("w");
    assert_eq!(decoded_w.value, 7);
    let spanned_w: Wrapper<u32, MarkerOnly> = decode_spanned("w.fln", &wrapped_txt).expect("sw");
    assert_eq!(spanned_w.value, 7);

    let left: Either<i32, String> = decode_text("e.fln", "First 42").expect("variant alias");
    assert_eq!(left, Either::Left(42));
    assert_eq!(encode_text(&left), "Left 42");
    let right: Either<i32, String> =
        decode_spanned("e2.fln", "Second \"hi\"").expect("spanned variant alias");
    assert_eq!(right, Either::Right("hi".to_owned()));

    let id = Id::<MarkerOnly>(1234, PhantomData);
    assert_eq!(encode_text(&id), "1234");
    let id_back: Id<MarkerOnly> = decode_spanned("id.fln", "1234").expect("transparent id");
    assert_eq!(id_back.0, 1234);

    let color = HexColor {
        rgb: 0x0000_ff80,
        cached: 0,
    };
    assert_eq!(encode_text(&color), "\"ff80\"");
    let color_back: HexColor = decode_spanned("c.fln", "\"ff80\"").expect("transparent hex");
    assert_eq!(color_back.rgb, 0x0000_ff80);
    assert_eq!(color_back.cached, 99);
}

#[cfg(feature = "macros")]
#[test]
fn derive_with_alias_and_multi_error_decode_errors() {
    use fln::{FromFln, FromSpannedFln, ToFln, decode_text_all};

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    #[fln(deny_unknown_fields)]
    struct Endpoint {
        #[fln(alias = "hostname", alias = "addr")]
        host: String,
        port: u16,
        #[fln(with = "hex_u32", default)]
        mask: u32,
        #[fln(skip, default = "default_computed")]
        internal: u32,
    }

    #[derive(Debug, PartialEq, Eq, ToFln, FromFln, FromSpannedFln)]
    #[fln(deny_unknown_fields)]
    enum Action {
        Run { cmd: String, retries: u8 },
        Pair(u8, bool),
    }

    let via_alias: Endpoint = decode_spanned(
        "ep.fln",
        "{ addr = \"127.0.0.1\"; port = 8080; mask = \"ff\" }",
    )
    .expect("alias + with");
    assert_eq!(
        via_alias,
        Endpoint {
            host: "127.0.0.1".to_owned(),
            port: 8080,
            mask: 0xff,
            internal: 99,
        }
    );
    assert_eq!(
        encode_text(&via_alias),
        r#"{ host = "127.0.0.1"; mask = "ff"; port = 8080 }"#
    );

    let dup_src = "{ host = \"a\"; addr = \"b\"; port = 80 }";
    let dup_err = decode_spanned::<Endpoint>("dup.fln", dup_src).expect_err("dup alias");
    let fln::Error::Decode(d) = dup_err else {
        panic!("expected decode error");
    };
    assert!(d.message().contains("duplicate field"));
    assert_eq!(&dup_src[d.span().expect("span").range()], "addr");

    let broken_src = "{\n  port = 99999\n  mask = \"zzzz\"\n  bogus = true\n}";
    let many_spanned = decode_spanned_all::<Endpoint>("broken.fln", broken_src)
        .expect_err("should collect 4 errors");
    let Errors::Decode(errs) = many_spanned else {
        panic!("expected DecodeErrors");
    };
    assert_eq!(errs.len(), 4, "got errors: {errs:?}");
    assert!(errs.errors()[0].message().contains("host"));
    assert_eq!(
        errs.errors()[1].path(),
        &[PathSegment::Field("port".to_owned())]
    );
    assert_eq!(
        &broken_src[errs.errors()[1].span().expect("port span").range()],
        "99999"
    );
    assert_eq!(
        errs.errors()[2].path(),
        &[PathSegment::Field("mask".to_owned())]
    );
    assert_eq!(
        &broken_src[errs.errors()[2].span().expect("mask span").range()],
        "\"zzzz\""
    );
    assert_eq!(
        errs.errors()[3].path(),
        &[PathSegment::Field("bogus".to_owned())]
    );
    assert_eq!(
        &broken_src[errs.errors()[3].span().expect("bogus span").range()],
        "bogus"
    );

    let many_unspanned =
        decode_text_all::<Endpoint>("broken.fln", broken_src).expect_err("4 unspanned errs");
    let Errors::Decode(u_errs) = many_unspanned else {
        panic!("expected DecodeErrors");
    };
    assert_eq!(u_errs.len(), 4);

    let bad_action = decode_spanned_all::<Action>("act.fln", "Run { retries = 999; extra = 1 }")
        .expect_err("3 variant errors");
    let Errors::Decode(a_errs) = bad_action else {
        panic!("expected DecodeErrors");
    };
    assert_eq!(a_errs.len(), 3, "got: {a_errs:?}");

    let bad_pair = decode_text_all::<Action>("pair.fln", "Pair 999 \"no\"").expect_err("2 args");
    let Errors::Decode(p_errs) = bad_pair else {
        panic!("expected DecodeErrors");
    };
    assert_eq!(p_errs.len(), 2);
    assert_eq!(p_errs.errors()[0].path(), &[PathSegment::Arg(0)]);
    assert_eq!(p_errs.errors()[1].path(), &[PathSegment::Arg(1)]);
}

#[test]
fn spanned_inner_error_preservation_render_snippets_and_std_types() {
    // Inner errors preserve exact source span instead of getting clobbered by alt fallback.
    let res_src = r#"Ok "bad""#;
    let res_err = decode_spanned::<Result<u32, String>>("r.fln", res_src).expect_err("bad Ok");
    let Error::Decode(ref dec) = res_err else {
        panic!("expected decode error");
    };
    assert_eq!(&res_src[dec.span().expect("span").range()], r#""bad""#);
    assert!(dec.message().contains("Unexpected string"));
    let snippet = res_err.render("r.fln", res_src);
    assert!(snippet.contains("r.fln:1:4"), "got:\n{snippet}");
    assert!(snippet.contains("^^^^^"), "got:\n{snippet}");

    let set_src = r#"Set ["oops"]"#;
    let set_err = decode_spanned::<BTreeSet<u32>>("s.fln", set_src).expect_err("bad Set");
    let Error::Decode(dec) = set_err else {
        panic!("expected decode error");
    };
    assert_eq!(&set_src[dec.span().expect("span").range()], r#""oops""#);

    let map_src = r#"Map [(1, "oops")]"#;
    let map_err = decode_spanned::<BTreeMap<u32, u32>>("m.fln", map_src).expect_err("bad Map");
    let Error::Decode(dec) = map_err else {
        panic!("expected decode error");
    };
    assert_eq!(&map_src[dec.span().expect("span").range()], r#""oops""#);

    // f32 overflow points directly at the overflowing token.
    let ovf_src = "1e308";
    let ovf_err = decode_spanned::<f32>("f.fln", ovf_src).expect_err("overflow");
    let Error::Decode(dec) = ovf_err else {
        panic!("expected decode error");
    };
    assert_eq!(&ovf_src[dec.span().expect("span").range()], "1e308");

    // Char accepts both `'x'` and legacy `"x"`.
    assert_eq!(decode_spanned::<char>("c", "'x'"), Ok('x'));
    assert_eq!(decode_spanned::<char>("c_old", r#""x""#), Ok('x'));

    // Std and AST spanned decode parity.
    assert_eq!(decode_spanned::<Box<u16>>("b", "42"), Ok(Box::new(42)));
    assert_eq!(decode_spanned::<[u8; 3]>("a", "[1, 2, 3]"), Ok([1, 2, 3]));
    assert!(decode_spanned::<[u8; 2]>("a_bad", "[1, 2, 3]").is_err());
    assert_eq!(
        decode_spanned::<NonZeroU16>("nz", "80"),
        Ok(NonZeroU16::new(80).expect("nz"))
    );
    assert!(decode_spanned::<NonZeroU16>("nz0", "0").is_err());
    assert_eq!(
        decode_spanned::<IpAddr>("ip", r#""127.0.0.1""#),
        Ok(IpAddr::V4(Ipv4Addr::LOCALHOST))
    );
    assert_eq!(
        decode_spanned::<SocketAddr>("sa", r#""127.0.0.1:8080""#),
        Ok(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8080))
    );
    assert_eq!(decode_spanned::<Float>("fl", "3.5"), Ok(Float::new(3.5)));
    assert_eq!(decode_spanned::<Span>("sp", "(1, 4)"), Ok(Span::new(1, 4)));
    let sv = decode_spanned::<SpannedValue>("sv", "0x10").expect("spanned value");
    assert_eq!(sv.as_int(), Some(16));
    assert_eq!(sv.span, Span::new(0, 4));

    // `Errors::render` joins rendered diagnostics for multi-error decode.
    let multi_src = "[\n  1,\n  999,\n  888\n]";
    let multi_err = decode_spanned_all::<Vec<u8>>("nums.fln", multi_src).expect_err("2 errs");
    let rendered_all = multi_err.render("nums.fln", multi_src);
    assert!(
        rendered_all.contains("nums.fln:3:3"),
        "got:\n{rendered_all}"
    );
    assert!(
        rendered_all.contains("nums.fln:4:3"),
        "got:\n{rendered_all}"
    );
}

#[test]
fn spanned_nan_constructor_expected_and_map_spans() {
    #[derive(Debug)]
    struct SpanlessBad(#[allow(dead_code)] u8);
    impl fln::FromSpannedFln for SpanlessBad {
        fn parse_spanned_fln(_value: &SpannedValue) -> fln::DecodeResult<Self> {
            Err(fln::DecodeError::new("boom"))
        }
    }

    // `FromSpannedFln` for `f64` rejects manually constructed non-finite floats.
    let nan_sp = fln::SpannedValue::new(
        fln::SpannedValueKind::Float {
            value: Float::new(f64::NAN),
            suffix: None,
            raw: None,
        },
        Span::new(0, 3),
    );
    let nan_err = fln::from_spanned_fln::<f64>(&nan_sp).expect_err("NaN rejected");
    assert_eq!(nan_err.span(), Some(Span::new(0, 3)));

    // `with_spanned_constructor` attaches expected labels on constructor mismatch.
    let other_con = parse_spanned("c", "Baz").expect("parses");
    let c_err = fln::with_spanned_constructor("Foo", &other_con, |_| Ok(())).expect_err("mismatch");
    assert_eq!(c_err.expected(), &["constructor `Foo`"]);

    // Fail-fast map decoding from spanned records attaches key/value spans on spanless errors.
    let map_src = "{ ok = 123 }";
    let map_err =
        decode_spanned::<BTreeMap<String, SpanlessBad>>("m.fln", map_src).expect_err("boom");
    let Error::Decode(dec) = map_err else {
        panic!("expected decode error");
    };
    assert_eq!(dec.span().and_then(|s| s.slice(map_src)), Some("123"));
}

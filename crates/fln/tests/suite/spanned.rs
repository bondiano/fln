use std::collections::BTreeMap;

use fln::{
    DecodeError, PathSegment, Spanned, SpannedRecordDecoder, decode_spanned, decode_text,
    encode_text, parse_spanned, parse_text, with_record_exact, with_spanned_record_exact,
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

#![no_main]

use std::collections::BTreeMap;

use fln::serde::{from_spanned_value, from_value, to_string, to_value};
use fln::{ParseLimits, Span, Value, parse_spanned_with_limits, parse_text_with_limits};
use libfuzzer_sys::fuzz_target;

const LIMITS: ParseLimits = ParseLimits {
    max_depth: 48,
    max_nodes: 10_000,
    max_collection_len: 1_000,
    max_input_size: 32 * 1024,
};

fuzz_target!(|data: &[u8]| {
    let Ok(src) = std::str::from_utf8(data) else {
        return;
    };

    let Ok(ast) = parse_text_with_limits("serde.fln", src, LIMITS) else {
        return;
    };
    let spanned = parse_spanned_with_limits("serde.fln", src, LIMITS)
        .expect("parse_spanned succeeds whenever parse_text succeeds");

    // Exercise dynamic `deserialize_any` across both Value and SpannedValue.
    let json_u = from_value::<serde_json::Value>(&ast);
    let json_s = from_spanned_value::<serde_json::Value>(&spanned);
    if let (Ok(ju), Ok(js)) = (&json_u, &json_s) {
        assert_eq!(ju, js);
        if let Ok(re_val) = to_value(ju) {
            if let Ok(text) = to_string(ju) {
                let reparsed = parse_text_with_limits("re.fln", &text, LIMITS)
                    .unwrap_or_else(|e| panic!("serde::to_string invalid FLN: {e}\n{text}"));
                assert_eq!(reparsed, re_val);
            }
        }
    }
    if let Err(err) = json_s {
        let _ = err.render("serde.fln", src);
    }

    // Exercise typed deserializers that previously had edge cases.
    let _ = from_value::<(i32, i32)>(&ast);
    let _ = from_spanned_value::<(i32, i32)>(&spanned);
    let _ = from_value::<[i32; 2]>(&ast);
    let _ = from_spanned_value::<[i32; 2]>(&spanned);
    let _ = from_value::<f32>(&ast);
    let _ = from_spanned_value::<f32>(&spanned);
    let _ = from_value::<char>(&ast);
    let _ = from_spanned_value::<char>(&spanned);
    let _ = from_value::<Span>(&ast);
    let _ = from_spanned_value::<Span>(&spanned);
    let _ = from_value::<Option<i64>>(&ast);
    let _ = from_spanned_value::<Option<i64>>(&spanned);
    let _ = from_value::<BTreeMap<String, Value>>(&ast);
    let _ = from_spanned_value::<BTreeMap<String, Value>>(&spanned);
});

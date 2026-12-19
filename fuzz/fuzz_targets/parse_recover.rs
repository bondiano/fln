#![no_main]

use fln_ast::{
    ParseLimits, parse_spanned_recover_with_limits, parse_spanned_with_limits,
    parse_text_with_limits,
};
use libfuzzer_sys::fuzz_target;

const FUZZ_LIMITS: ParseLimits = ParseLimits {
    max_depth: 64,
    max_nodes: 20_000,
    max_collection_len: 2_000,
    max_input_size: 64 * 1024,
};

fuzz_target!(|data: &[u8]| {
    let Ok(src) = std::str::from_utf8(data) else {
        return;
    };

    let unspanned = parse_text_with_limits("fuzz.fln", src, FUZZ_LIMITS);
    let spanned = parse_spanned_with_limits("fuzz.fln", src, FUZZ_LIMITS);
    let recovered = parse_spanned_recover_with_limits("fuzz.fln", src, FUZZ_LIMITS);

    match (unspanned, spanned) {
        (Ok(val), Ok(sp)) => {
            assert_eq!(sp.to_value(), val);
            assert!(recovered.errors.is_empty());
            assert_eq!(recovered.value.map(|v| v.into_value()), Some(val));
        }
        (Err(_), Err(_)) => {
            assert!(!recovered.errors.is_empty());
        }
        (a, b) => panic!("parse_text and parse_spanned disagreed: {a:?} vs {b:?}"),
    }
});

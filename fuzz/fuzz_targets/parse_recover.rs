#![no_main]

use fln_ast::{
    LineIndex, ParseLimits, Span, SpannedValue, SpannedValueKind,
    parse_spanned_recover_with_limits, parse_spanned_with_limits, parse_text_with_limits,
};
use libfuzzer_sys::fuzz_target;

const FUZZ_LIMITS: ParseLimits = ParseLimits {
    max_depth: 64,
    max_nodes: 20_000,
    max_collection_len: 2_000,
    max_input_size: 64 * 1024,
};

fn assert_valid_span(src: &str, span: Span) {
    assert!(
        span.start <= span.end && span.end <= src.len(),
        "span out of bounds: {span:?} for len {}",
        src.len()
    );
    assert!(
        src.is_char_boundary(span.start) && src.is_char_boundary(span.end),
        "span not on UTF-8 char boundary: {span:?}"
    );
}

fn check_spanned_tree(src: &str, node: &SpannedValue) {
    assert_valid_span(src, node.span);
    match &node.kind {
        SpannedValueKind::Unit
        | SpannedValueKind::Bool(_)
        | SpannedValueKind::Int { .. }
        | SpannedValueKind::BigInt { .. }
        | SpannedValueKind::Float { .. }
        | SpannedValueKind::Char { .. }
        | SpannedValueKind::String { .. } => {}
        SpannedValueKind::Tuple(items) | SpannedValueKind::List(items) => {
            for item in items {
                check_spanned_tree(src, item);
            }
        }
        SpannedValueKind::Record(fields) => {
            for field in fields {
                assert_valid_span(src, field.span);
                assert_valid_span(src, field.name.span());
                check_spanned_tree(src, &field.value);
            }
        }
        SpannedValueKind::Constructor(con) => {
            for seg in &con.path {
                assert_valid_span(src, seg.span());
            }
            assert_valid_span(src, con.name.span());
            for arg in &con.args {
                check_spanned_tree(src, arg);
            }
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let Ok(src) = std::str::from_utf8(data) else {
        return;
    };

    let unspanned = parse_text_with_limits("fuzz.fln", src, FUZZ_LIMITS);
    let spanned = parse_spanned_with_limits("fuzz.fln", src, FUZZ_LIMITS);
    let recovered = parse_spanned_recover_with_limits("fuzz.fln", src, FUZZ_LIMITS);

    let line_index = LineIndex::new(src);
    for err in &recovered.errors {
        assert_valid_span(src, err.span());
        let lc = line_index.line_col(src, err.span().start);
        assert_eq!(lc.line, err.line());
        assert_eq!(lc.column, err.column());
        let _ = err.render(src);
    }
    if let Some(ref tree) = recovered.value {
        check_spanned_tree(src, tree);
    }

    match (unspanned, spanned) {
        (Ok(val), Ok(sp)) => {
            check_spanned_tree(src, &sp);
            assert_eq!(sp.to_value(), val);
            assert!(recovered.errors.is_empty());
            assert_eq!(recovered.value.map(|v| v.into_value()), Some(val));
        }
        (Err(e1), Err(e2)) => {
            assert_valid_span(src, e1.span());
            assert_valid_span(src, e2.span());
            let _ = e1.render(src);
            assert!(!recovered.errors.is_empty());
        }
        (a, b) => panic!("parse_text and parse_spanned disagreed: {a:?} vs {b:?}"),
    }
});

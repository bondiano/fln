#![no_main]

use fln_literals::{
    InterpolationMode, StringScanOutcome, bigint_digits, bigint_to_decimal, decode_char,
    decode_string, decode_string_mapped, escape_char, escape_string, raw_string_hashes,
    scan_block_comment_recover, scan_char_recover, scan_line_comment, scan_number_recover,
    scan_raw_string_recover, scan_string_recover,
};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(src) = std::str::from_utf8(data) else {
        return;
    };
    if src.is_empty() {
        return;
    }

    let num = scan_number_recover(src, 0, |_| {});
    assert!(num.end <= src.len());
    assert!(src.is_char_boundary(num.end));
    let _ = bigint_to_decimal(&bigint_digits(&src[..num.end]));

    for mode in [InterpolationMode::Reject, InterpolationMode::StopAtHole] {
        let outcome = scan_string_recover(src, 0, mode, |_| {});
        let end = match outcome {
            StringScanOutcome::Closed { end, .. } | StringScanOutcome::Hole { end } => end,
        };
        assert!(end <= src.len());
        assert!(src.is_char_boundary(end));
        let token = &src[..end];
        let decoded = decode_string(token);
        let mapped = decode_string_mapped(token);
        assert_eq!(mapped.text, decoded);
        for u in &mapped.units {
            assert!(u.decoded_start <= u.decoded_end && u.decoded_end <= mapped.text.len());
            assert!(u.raw_start <= u.raw_end && u.raw_end <= token.len());
        }
        let _ = escape_string(&decoded);
    }

    if raw_string_hashes(src, 0).is_some() {
        let outcome = scan_raw_string_recover(src, 0, |_| {});
        let end = match outcome {
            StringScanOutcome::Closed { end, .. } | StringScanOutcome::Hole { end } => end,
        };
        assert!(end <= src.len());
        assert!(src.is_char_boundary(end));
        let token = &src[..end];
        let decoded = decode_string(token);
        let mapped = decode_string_mapped(token);
        assert_eq!(mapped.text, decoded);
    }

    if let Some(end) = scan_char_recover(src, 0, |_| {}) {
        assert!(end <= src.len());
        assert!(src.is_char_boundary(end));
        if let Some(ch) = decode_char(&src[..end]) {
            let escaped = format!("'{}'", escape_char(ch));
            assert_eq!(decode_char(&escaped), Some(ch));
        }
    }

    if let Some((end, _)) = scan_line_comment(src, 0) {
        assert!(end <= src.len());
        assert!(src.is_char_boundary(end));
    }

    let block_end = scan_block_comment_recover(src, 0, |_| {});
    assert!(block_end <= src.len());
    assert!(src.is_char_boundary(block_end));
});

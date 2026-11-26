//! Literal scanning, decoding, offset mapping, and escaping benchmarks for `fln-literals`.
//!
//! Run with:
//! `cargo bench -p fln-literals --bench literals`

use std::fmt::Write as _;
use std::hint::black_box;
use std::time::Instant;

use fln_literals::{
    InterpolationMode, Keyword, StringScanOutcome, bigint_value, decode_string,
    decode_string_mapped, escape_string, float32_value, integer_value, is_integer_literal,
    is_valid_module_name, number_value, scan_block_comment_recover, scan_line_comment,
    scan_number_recover, scan_raw_string_recover, scan_string_recover,
};

const WARMUP_ITERS: usize = 3;
const MEASURE_ITERS: usize = 15;

fn bench<F: FnMut() -> u64>(name: &str, bytes_per_iter: usize, mut f: F) {
    for _ in 0..WARMUP_ITERS {
        let _ = black_box(f());
    }
    let mut samples_ns = Vec::with_capacity(MEASURE_ITERS);
    let mut checksum = 0_u64;
    for _ in 0..MEASURE_ITERS {
        let started = Instant::now();
        checksum = checksum.wrapping_add(black_box(f()));
        samples_ns.push(started.elapsed().as_nanos());
    }
    samples_ns.sort_unstable();
    let best_nanos = samples_ns[0];
    let mid_nanos = samples_ns[samples_ns.len() / 2];
    #[expect(clippy::cast_precision_loss, reason = "benchmark reporting precision")]
    let median_ms = (mid_nanos as f64) / 1_000_000.0;
    #[expect(clippy::cast_precision_loss, reason = "benchmark reporting precision")]
    let min_ms = (best_nanos as f64) / 1_000_000.0;
    #[expect(clippy::cast_precision_loss, reason = "benchmark reporting precision")]
    let mib_s =
        ((bytes_per_iter as f64) / (1024.0 * 1024.0)) / ((mid_nanos as f64) / 1_000_000_000.0);
    println!(
        "{name:<28} median {median_ms:8.3} ms | min {min_ms:8.3} ms | {mib_s:7.2} MiB/s | checksum {checksum}"
    );
}

fn build_numbers() -> Vec<String> {
    (0_usize..20_000)
        .map(|i| match i % 10 {
            0 => format!("{i}"),
            1 => format!("{}", i * 137 + 19),
            2 => format!("{i}i32"),
            3 => format!("{}_{:03}_{:03}u64", i + 1, i % 1000, (i * 7) % 1000),
            4 => format!("0x{:X}", i + 0x1000),
            5 => format!("0x{:X}_{:04X}u32", (i % 255) + 1, i & 0xFFFF),
            6 => format!("0o{:o}", i + 64),
            7 => format!("0b{:b}", i + 16),
            8 => format!("{}.{:03}e-2f32", i + 1, i % 1000),
            _ => format!("{i}000000000000n"),
        })
        .collect()
}

fn build_strings() -> (Vec<String>, Vec<String>) {
    let strings: Vec<String> = (0_usize..10_000)
        .map(|i| match i % 5 {
            0 => format!("\"plain ascii string payload number {i} without any escapes at all\""),
            1 => format!("\"short_{i}\""),
            2 => format!("\"escaped\\nline\\t\\\"quote\\\"\\\\slash\\u{{1F600}}_{i}\""),
            3 => format!("\"hello \\{{user_{i}}} welcome\""),
            _ => format!(
                "\"\"\"\n    line one {i}\n      indented line two\n    line three\n    \"\"\""
            ),
        })
        .collect();
    let raw_strings: Vec<String> = (0_usize..10_000)
        .map(|i| match i % 3 {
            0 => format!("r\"C:\\Users\\flick\\src\\module_{i}.fl\""),
            1 => format!("r#\"SELECT * FROM items WHERE id = {i} AND name = \"ok\"\"#"),
            _ => format!("r###\"nested \"# and \"## inside raw literal {i}\"###"),
        })
        .collect();
    (strings, raw_strings)
}

fn build_comments() -> Vec<String> {
    (0_usize..20_000)
        .map(|i| match i % 3 {
            0 => format!("// ordinary line comment number {i} with typical prose\n"),
            1 => format!("/// documentation comment describing item_{i} and its invariants\n"),
            _ => format!("/* outer block comment /* nested {i} */ tail text */"),
        })
        .collect()
}

fn bench_numbers(numbers: &[String]) {
    let num_bytes: usize = numbers.iter().map(String::len).sum();
    bench("scan_number_recover", num_bytes, || {
        let mut total = 0_u64;
        for s in numbers {
            let mut errs = 0_u64;
            let scanned = scan_number_recover(black_box(s), 0, |_| {
                errs += 1;
            });
            total = total.wrapping_add(scanned.end as u64).wrapping_add(errs);
        }
        total
    });

    bench("decode_numbers", num_bytes, || {
        let mut total = 0_u64;
        for s in numbers {
            let s = black_box(s.as_str());
            if is_integer_literal(s) {
                if let Some(v) = integer_value(s) {
                    #[expect(clippy::cast_possible_truncation, reason = "checksum folding")]
                    let low = v.unsigned_abs() as u64;
                    total = total.wrapping_add(low);
                }
            } else if let Some(v) = bigint_value(s) {
                #[expect(clippy::cast_possible_truncation, reason = "checksum folding")]
                let low = v.unsigned_abs() as u64;
                total = total.wrapping_add(low);
            } else if s.ends_with("f32") {
                if let Some(v) = float32_value(s) {
                    total = total.wrapping_add(u64::from(v.to_bits()));
                }
            } else if let Some(v) = number_value(s) {
                total = total.wrapping_add(v.to_bits());
            }
        }
        total
    });
}

fn bench_strings(strings: &[String], raw_strings: &[String]) {
    let str_bytes: usize = strings.iter().map(String::len).sum();
    let raw_bytes: usize = raw_strings.iter().map(String::len).sum();

    bench("scan_string_recover", str_bytes, || {
        let mut total = 0_u64;
        for s in strings {
            let mut errs = 0_u64;
            let out = scan_string_recover(black_box(s), 0, InterpolationMode::StopAtHole, |_| {
                errs += 1;
            });
            let end = match out {
                StringScanOutcome::Closed { end, .. } | StringScanOutcome::Hole { end } => end,
            };
            total = total.wrapping_add(end as u64).wrapping_add(errs);
        }
        total
    });

    bench("scan_raw_string_recover", raw_bytes, || {
        let mut total = 0_u64;
        for s in raw_strings {
            let mut errs = 0_u64;
            let out = scan_raw_string_recover(black_box(s), 0, |_| {
                errs += 1;
            });
            let end = match out {
                StringScanOutcome::Closed { end, .. } | StringScanOutcome::Hole { end } => end,
            };
            total = total.wrapping_add(end as u64).wrapping_add(errs);
        }
        total
    });

    bench("decode_string", str_bytes + raw_bytes, || {
        let mut total = 0_u64;
        for s in strings.iter().chain(raw_strings) {
            total = total.wrapping_add(decode_string(black_box(s)).len() as u64);
        }
        total
    });

    bench("decode_string_mapped", str_bytes + raw_bytes, || {
        let mut total = 0_u64;
        for s in strings.iter().chain(raw_strings) {
            let m = decode_string_mapped(black_box(s));
            total = total
                .wrapping_add(m.text.len() as u64)
                .wrapping_add(m.units.len() as u64);
        }
        total
    });
}

fn main() {
    let numbers = build_numbers();
    let (strings, raw_strings) = build_strings();
    let comments = build_comments();
    let comment_bytes: usize = comments.iter().map(String::len).sum();
    let words: Vec<&str> = [
        "let",
        "module",
        "match",
        "import",
        "foreign",
        "orelse",
        "catch",
        "where",
        "alpha",
        "beta_2",
        "result",
        "config",
        "value",
        "handler",
        "Response",
        "App.Auth.Users",
    ]
    .iter()
    .copied()
    .cycle()
    .take(160_000)
    .collect();
    let word_bytes: usize = words.iter().map(|w| w.len()).sum();

    bench_numbers(&numbers);
    bench_strings(&strings, &raw_strings);

    bench("scan_comments", comment_bytes, || {
        let mut total = 0_u64;
        for c in &comments {
            let c = black_box(c.as_str());
            if c.starts_with("//") {
                if let Some((end, _)) = scan_line_comment(c, 0) {
                    total = total.wrapping_add(end as u64);
                }
            } else {
                let mut errs = 0_u64;
                let end = scan_block_comment_recover(c, 0, |_| {
                    errs += 1;
                });
                total = total.wrapping_add(end as u64).wrapping_add(errs);
            }
        }
        total
    });

    bench("keywords_and_modules", word_bytes, || {
        let mut total = 0_u64;
        for &w in &words {
            let w = black_box(w);
            if Keyword::parse(w).is_some() {
                total = total.wrapping_add(1);
            }
            if is_valid_module_name(w) {
                total = total.wrapping_add(2);
            }
        }
        total
    });

    let mut plain_payload = String::new();
    for i in 0..2_000 {
        let _ = writeln!(
            plain_payload,
            "entry_{i}: normal text with \"quotes\" and \\backslash and \t tab"
        );
    }
    bench("escape_string", plain_payload.len(), || {
        escape_string(black_box(&plain_payload)).len() as u64
    });
}

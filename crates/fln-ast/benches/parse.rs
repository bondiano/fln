//! Parsing and rendering benchmarks for `fln-ast`.
//!
//! Run with:
//! `cargo bench -p fln-ast --bench parse`

use std::fmt::Write as _;
use std::hint::black_box;
use std::time::Instant;

use fln_ast::{
    LayoutOptions, format_text_with_options, parse_spanned, parse_spanned_recover, parse_text,
    render_text,
};

const WARMUP_ITERS: usize = 3;
const MEASURE_ITERS: usize = 15;

fn build_fln_document(entries: usize) -> String {
    let mut out = String::with_capacity(entries * 420);
    out.push_str("// Generated benchmark FLN document\nApp.Config {\n  version = (0, 1, 0)\n  services = [\n");
    for i in 0..entries {
        let _ = writeln!(
            out,
            "    App.Service {{\n\
             \x20     name = \"service-{i}\"\n\
             \x20     host = \"10.0.{}.{}\"\n\
             \x20     port = {}u16\n\
             \x20     weight = {}.5\n\
             \x20     enabled = {}\n\
             \x20     limit = 1_000_000_{:03}n\n\
             \x20     pattern = r#\"^/api/v1/item_{i}/[0-9]+$\"#\n\
             \x20     note = \"line1\\nline2\\t\\\"quoted\\\" {i}\"\n\
             \x20     tags = [\"prod\", \"tier-{}\", \"region-{}\"]\n\
             \x20     retry = Some (3, 1.25e-1f32)\n\
             \x20     fallback = None\n\
             \x20   }},",
            (i / 255) % 255,
            i % 255,
            8000 + (i % 1000),
            (i % 100) + 1,
            if i % 2 == 0 { "true" } else { "false" },
            i % 1000,
            i % 4,
            i % 8,
        );
    }
    out.push_str("  ]\n}\n");
    out
}

fn bench<F: FnMut() -> usize>(name: &str, bytes_per_iter: usize, mut f: F) {
    for _ in 0..WARMUP_ITERS {
        let _ = black_box(f());
    }
    let mut samples_ns = Vec::with_capacity(MEASURE_ITERS);
    let mut checksum = 0_usize;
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

fn build_commented_fln_document(entries: usize) -> String {
    let mut out = String::with_capacity(entries * 520);
    out.push_str("// Generated benchmark FLN document with comments & rich literals\nApp.Config {\n  // Version tuple\n  version = (0, 3, 0)\n  services = [\n");
    for i in 0..entries {
        let _ = writeln!(
            out,
            "    // Service entry {i}\n\
             \x20   App.Service {{\n\
             \x20     name = \"service-{i}\" // primary name\n\
             \x20     flags = 0x{:04X}\n\
             \x20     port = {}u16\n\
             \x20     limit = 1_000_000_{:03}n\n\
             \x20     pattern = r#\"^/api/v1/item_{i}/[0-9]+$\"#\n\
             \x20     /* block note {i} */\n\
             \x20     banner = \"\"\"\n\
             \x20       Hello service-{i}\n\
             \x20         line two\n\
             \x20       \"\"\"\n\
             \x20     retry = Some (3, 1.25e-1f32)\n\
             \x20   }},",
            i & 0xFFFF,
            8000 + (i % 1000),
            i % 1000,
        );
    }
    out.push_str("  ]\n}\n");
    out
}

fn main() {
    let doc = build_fln_document(1_000);
    #[expect(clippy::cast_precision_loss, reason = "reporting")]
    let doc_kib = doc.len() as f64 / 1024.0;
    println!("FLN document: {} bytes ({doc_kib:.2} KiB)", doc.len());

    bench("fln_parse_spanned", doc.len(), || {
        let v = parse_spanned("bench.fln", black_box(&doc)).expect("valid bench document");
        v.span.end
    });

    bench("fln_parse_text", doc.len(), || {
        let v = parse_text("bench.fln", black_box(&doc)).expect("valid bench document");
        v.kind_name().len()
    });

    bench("fln_parse_recover", doc.len(), || {
        let out = parse_spanned_recover("bench.fln", black_box(&doc));
        out.value.map_or(0, |v| v.span.end) + out.errors.len()
    });

    let ast = parse_text("bench.fln", &doc).expect("valid bench document");
    bench("fln_render_text", doc.len(), || {
        render_text(black_box(&ast)).len()
    });

    bench("fln_format_text", doc.len(), || {
        format_text_with_options("bench.fln", black_box(&doc), LayoutOptions::flick())
            .expect("valid bench document")
            .len()
    });

    let commented = build_commented_fln_document(500);
    #[expect(clippy::cast_precision_loss, reason = "reporting")]
    let commented_kib = commented.len() as f64 / 1024.0;
    println!(
        "Commented FLN document: {} bytes ({commented_kib:.2} KiB)",
        commented.len()
    );
    bench("fln_format_commented", commented.len(), || {
        format_text_with_options("bench.fln", black_box(&commented), LayoutOptions::flick())
            .expect("valid commented bench document")
            .len()
    });
}

#![no_main]

use fln_ast::{
    LayoutOptions, PageWidth, ParseLimits, RenderMode, collect_comments, format_text_with_limits,
    parse_spanned_with_limits, parse_text_with_limits, pretty_spanned_with_header,
    pretty_with_header, try_pretty_spanned_text, try_render_spanned_text,
};
use libfuzzer_sys::fuzz_target;

const FUZZ_LIMITS: ParseLimits = ParseLimits {
    max_depth: 48,
    max_nodes: 10_000,
    max_collection_len: 1_000,
    max_input_size: 32 * 1024,
};

fn normalize_comment(raw: &str) -> String {
    raw.lines().map(str::trim).collect::<Vec<_>>().join("\n")
}

fuzz_target!(|data: &[u8]| {
    let Ok(src) = std::str::from_utf8(data) else {
        return;
    };

    let Ok(orig_ast) = parse_text_with_limits("fuzz.fln", src, FUZZ_LIMITS) else {
        let _ = format_text_with_limits("fuzz.fln", src, LayoutOptions::default(), FUZZ_LIMITS);
        return;
    };

    let spanned = parse_spanned_with_limits("fuzz.fln", src, FUZZ_LIMITS)
        .expect("parse_spanned succeeds whenever parse_text succeeds");
    let rendered = try_render_spanned_text(&spanned, RenderMode::Fln)
        .expect("parsed spanned tree is renderable in Fln mode");
    let reparsed_rendered = parse_text_with_limits("rendered.fln", &rendered, FUZZ_LIMITS)
        .expect("rendered spanned output must re-parse");
    assert_eq!(reparsed_rendered, orig_ast);

    let pretty_spanned =
        try_pretty_spanned_text(&spanned, LayoutOptions::flick(), RenderMode::Fln)
            .expect("parsed spanned tree pretty-prints in Fln mode");
    let reparsed_pretty = parse_text_with_limits("pretty.fln", &pretty_spanned, FUZZ_LIMITS)
        .expect("pretty spanned output must re-parse");
    assert_eq!(reparsed_pretty, orig_ast);

    let with_hdr = pretty_with_header(&orig_ast, &["auto\ngenerated"], LayoutOptions::default());
    let reparsed_hdr = parse_text_with_limits("hdr.fln", &with_hdr, FUZZ_LIMITS)
        .expect("pretty_with_header output must re-parse");
    assert_eq!(reparsed_hdr, orig_ast);

    let sp_hdr = pretty_spanned_with_header(&spanned, &["line1\r\nline2"], LayoutOptions::flick());
    let reparsed_sp_hdr = parse_text_with_limits("sp_hdr.fln", &sp_hdr, FUZZ_LIMITS)
        .expect("pretty_spanned_with_header output must re-parse");
    assert_eq!(reparsed_sp_hdr, orig_ast);

    let orig_comments: Vec<String> = collect_comments(src)
        .iter()
        .map(|c| normalize_comment(c.text(src)))
        .collect();

    let layouts = [
        LayoutOptions::default(),
        LayoutOptions::flick(),
        LayoutOptions {
            page_width: PageWidth::Unbounded,
        },
        LayoutOptions {
            page_width: PageWidth::AvailablePerLine {
                line_width: 40,
                ribbon_fraction: 0.5,
            },
        },
        LayoutOptions {
            page_width: PageWidth::AvailablePerLine {
                line_width: 28,
                ribbon_fraction: 1.0,
            },
        },
        LayoutOptions {
            page_width: PageWidth::AvailablePerLine {
                line_width: 1,
                ribbon_fraction: 1.0,
            },
        },
    ];

    for opts in layouts {
        let formatted = format_text_with_limits("fuzz.fln", src, opts, FUZZ_LIMITS)
            .expect("format_text succeeds on valid FLN");
        let reparsed = parse_text_with_limits("formatted.fln", &formatted, FUZZ_LIMITS)
            .unwrap_or_else(|e| panic!("formatted output failed to parse: {e}\n{formatted}"));
        assert_eq!(
            reparsed, orig_ast,
            "AST changed:\nsrc:\n{src}\nfmt:\n{formatted}"
        );

        let fmt_comments: Vec<String> = collect_comments(&formatted)
            .iter()
            .map(|c| normalize_comment(c.text(&formatted)))
            .collect();
        assert_eq!(
            fmt_comments, orig_comments,
            "comments changed:\nsrc:\n{src}\nfmt:\n{formatted}"
        );

        let second = format_text_with_limits("second.fln", &formatted, opts, FUZZ_LIMITS)
            .expect("second format succeeds");
        assert_eq!(
            second, formatted,
            "format_text not idempotent:\nfirst:\n{formatted}\nsecond:\n{second}"
        );
    }
});

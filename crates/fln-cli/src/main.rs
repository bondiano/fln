//! Command-line tool for formatting, validating, and converting FLN files.

#![forbid(unsafe_code)]

use std::fs;
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use fln::serde::{from_spanned_value, to_value};
use fln::{
    LayoutOptions, LineIndex, PageWidth, ParseLimits, RenderMode, format_text_with_limits,
    parse_spanned_recover_with_limits, parse_spanned_with_limits, try_pretty_text, try_render_text,
    validate_spanned_renderable,
};

#[derive(Debug, Parser)]
#[command(
    name = "fln",
    version,
    about = "Format, validate, and convert FLN (Flick Literal Notation) files"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Format FLN files in-place or read from stdin.
    Fmt(FmtArgs),
    /// Check FLN syntax (and optionally strict Flick compatibility).
    Check(CheckArgs),
    /// Convert an FLN document into JSON.
    ToJson(ToJsonArgs),
    /// Convert a JSON document into FLN.
    FromJson(FromJsonArgs),
}

#[derive(Debug, Clone, Copy, Args)]
#[expect(
    clippy::struct_field_names,
    reason = "clap derives --max-* CLI flags directly from field names"
)]
struct LimitArgs {
    /// Maximum AST nesting depth.
    #[arg(long)]
    max_depth: Option<u32>,
    /// Maximum number of parsed AST nodes.
    #[arg(long)]
    max_nodes: Option<usize>,
    /// Maximum length of a single list, tuple, record, or constructor argument list.
    #[arg(long)]
    max_collection_len: Option<usize>,
    /// Maximum input byte length.
    #[arg(long)]
    max_input_size: Option<usize>,
}

impl LimitArgs {
    fn to_parse_limits(self) -> ParseLimits {
        let mut limits = ParseLimits::default();
        if let Some(v) = self.max_depth {
            limits.max_depth = v;
        }
        if let Some(v) = self.max_nodes {
            limits.max_nodes = v;
        }
        if let Some(v) = self.max_collection_len {
            limits.max_collection_len = v;
        }
        if let Some(v) = self.max_input_size {
            limits.max_input_size = v;
        }
        limits
    }
}

#[derive(Debug, Clone, Copy, Args)]
struct LayoutArgs {
    /// Use the 100-column Flick layout preset.
    #[arg(long)]
    flick: bool,
    /// Target line width in columns (`0` for unbounded).
    #[arg(long)]
    width: Option<usize>,
}

impl LayoutArgs {
    fn to_layout_options(self) -> LayoutOptions {
        let mut options = if self.flick {
            LayoutOptions::flick()
        } else {
            LayoutOptions::default()
        };
        if let Some(width) = self.width {
            options.page_width = if width == 0 {
                PageWidth::Unbounded
            } else {
                PageWidth::AvailablePerLine {
                    line_width: width,
                    ribbon_fraction: 1.0,
                }
            };
        }
        options
    }
}

#[derive(Debug, Args)]
struct FmtArgs {
    /// Input files (reads stdin if omitted or `-`).
    files: Vec<PathBuf>,
    /// Exit with non-zero status if any input is not already formatted.
    #[arg(long)]
    check: bool,
    /// Write formatted output to stdout instead of modifying files in-place.
    #[arg(long)]
    stdout: bool,
    #[command(flatten)]
    layout: LayoutArgs,
    #[command(flatten)]
    limits: LimitArgs,
}

#[derive(Debug, Args)]
struct CheckArgs {
    /// Input files (reads stdin if omitted or `-`).
    files: Vec<PathBuf>,
    /// Also enforce strict Flick expression compatibility (`RenderMode::StrictFlick`).
    #[arg(long)]
    strict_flick: bool,
    #[command(flatten)]
    limits: LimitArgs,
}

#[derive(Debug, Args)]
struct ToJsonArgs {
    /// Input file (reads stdin if omitted or `-`).
    file: Option<PathBuf>,
    /// Emit single-line compact JSON instead of pretty-printed JSON.
    #[arg(long)]
    compact: bool,
    #[command(flatten)]
    limits: LimitArgs,
}

#[derive(Debug, Args)]
struct FromJsonArgs {
    /// Input JSON file (reads stdin if omitted or `-`).
    file: Option<PathBuf>,
    /// Emit single-line compact FLN instead of pretty-printed FLN.
    #[arg(long)]
    compact: bool,
    /// Enforce strict Flick compatibility when rendering FLN.
    #[arg(long)]
    strict_flick: bool,
    #[command(flatten)]
    layout: LayoutArgs,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let ok = match cli.command {
        Command::Fmt(args) => run_fmt(&args),
        Command::Check(args) => run_check(&args),
        Command::ToJson(args) => run_to_json(&args),
        Command::FromJson(args) => run_from_json(&args),
    };
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn read_source(path: Option<&Path>, max_input_size: Option<usize>) -> io::Result<(String, String)> {
    match path {
        None => read_reader("<stdin>", io::stdin().lock(), max_input_size),
        Some(p) if p.as_os_str() == "-" => {
            read_reader("<stdin>", io::stdin().lock(), max_input_size)
        }
        Some(p) => {
            let name = p.display().to_string();
            let file = fs::File::open(p)?;
            if let Some(limit) = max_input_size
                && let Ok(meta) = file.metadata()
                && meta.is_file()
                && meta.len() > u64::try_from(limit).unwrap_or(u64::MAX)
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "input size ({} bytes) exceeds limit of {limit} bytes",
                        meta.len()
                    ),
                ));
            }
            read_reader(&name, file, max_input_size)
        }
    }
}

fn read_reader(
    name: &str,
    mut reader: impl io::Read,
    max_input_size: Option<usize>,
) -> io::Result<(String, String)> {
    let bytes = if let Some(limit) = max_input_size {
        let cap = u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1);
        let mut buf = Vec::new();
        reader.take(cap).read_to_end(&mut buf)?;
        if buf.len() > limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("input size exceeds limit of {limit} bytes"),
            ));
        }
        buf
    } else {
        let mut buf = Vec::new();
        reader.read_to_end(&mut buf)?;
        buf
    };
    let text =
        String::from_utf8(bytes).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    Ok((name.to_owned(), text))
}

fn write_stdout(text: &str) -> bool {
    let mut out = io::stdout().lock();
    if let Err(err) = out.write_all(text.as_bytes()) {
        eprintln!("error: failed to write stdout: {err}");
        return false;
    }
    true
}

fn run_fmt(args: &FmtArgs) -> bool {
    let options = args.layout.to_layout_options();
    let limits = args.limits.to_parse_limits();

    if args.files.is_empty() {
        return format_one(None, args.check, true, options, limits);
    }

    let mut all_ok = true;
    for path in &args.files {
        let is_stdin = path.as_os_str() == "-";
        let to_stdout = args.stdout || is_stdin;
        let path_opt = if is_stdin { None } else { Some(path.as_path()) };
        if !format_one(path_opt, args.check, to_stdout, options, limits) {
            all_ok = false;
        }
    }
    all_ok
}

fn format_one(
    path: Option<&Path>,
    check: bool,
    to_stdout: bool,
    options: LayoutOptions,
    limits: ParseLimits,
) -> bool {
    let (name, source) = match read_source(path, Some(limits.max_input_size)) {
        Ok(pair) => pair,
        Err(err) => {
            let label = path.map_or_else(|| "<stdin>".to_owned(), |p| p.display().to_string());
            eprintln!("error: cannot read `{label}`: {err}");
            return false;
        }
    };

    let mut formatted = match format_text_with_limits(&name, &source, options, limits) {
        Ok(text) => text,
        Err(err) => {
            eprintln!("{}", err.render(&source));
            return false;
        }
    };
    formatted.push('\n');

    if check {
        if source != formatted {
            eprintln!("unformatted: {name}");
            return false;
        }
        return true;
    }

    if to_stdout {
        return write_stdout(&formatted);
    }

    if let Some(target) = path
        && source != formatted
        && let Err(err) = fs::write(target, formatted)
    {
        eprintln!("error: cannot write `{}`: {err}", target.display());
        return false;
    }
    true
}

fn run_check(args: &CheckArgs) -> bool {
    let limits = args.limits.to_parse_limits();
    if args.files.is_empty() {
        return check_one(None, args.strict_flick, limits);
    }

    let mut all_ok = true;
    for path in &args.files {
        let path_opt = if path.as_os_str() == "-" {
            None
        } else {
            Some(path.as_path())
        };
        if !check_one(path_opt, args.strict_flick, limits) {
            all_ok = false;
        }
    }
    all_ok
}

fn check_one(path: Option<&Path>, strict_flick: bool, limits: ParseLimits) -> bool {
    let (name, source) = match read_source(path, Some(limits.max_input_size)) {
        Ok(pair) => pair,
        Err(err) => {
            let label = path.map_or_else(|| "<stdin>".to_owned(), |p| p.display().to_string());
            eprintln!("error: cannot read `{label}`: {err}");
            return false;
        }
    };

    let recovered = parse_spanned_recover_with_limits(&name, &source, limits);
    if !recovered.errors.is_empty() {
        let index = LineIndex::new(&source);
        for err in &recovered.errors {
            eprintln!("{}", err.render_with_index(&source, &index));
        }
        return false;
    }

    if strict_flick
        && let Some(spanned) = &recovered.value
        && let Err(err) = validate_spanned_renderable(spanned, RenderMode::StrictFlick)
    {
        eprintln!("error: {name}: {err}");
        return false;
    }

    true
}

fn run_to_json(args: &ToJsonArgs) -> bool {
    let limits = args.limits.to_parse_limits();
    let (name, source) = match read_source(args.file.as_deref(), Some(limits.max_input_size)) {
        Ok(pair) => pair,
        Err(err) => {
            let label = args
                .file
                .as_deref()
                .map_or_else(|| "<stdin>".to_owned(), |p| p.display().to_string());
            eprintln!("error: cannot read `{label}`: {err}");
            return false;
        }
    };

    let spanned = match parse_spanned_with_limits(&name, &source, limits) {
        Ok(ast) => ast,
        Err(err) => {
            eprintln!("{}", err.render(&source));
            return false;
        }
    };

    let json: serde_json::Value = match from_spanned_value(&spanned) {
        Ok(val) => val,
        Err(err) => {
            eprintln!("{}", err.render(&name, &source));
            return false;
        }
    };

    let rendered = if args.compact {
        serde_json::to_string(&json)
    } else {
        serde_json::to_string_pretty(&json)
    };
    match rendered {
        Ok(mut text) => {
            text.push('\n');
            write_stdout(&text)
        }
        Err(err) => {
            eprintln!("error: failed to serialize JSON: {err}");
            false
        }
    }
}

fn run_from_json(args: &FromJsonArgs) -> bool {
    let (name, source) = match read_source(args.file.as_deref(), None) {
        Ok(pair) => pair,
        Err(err) => {
            let label = args
                .file
                .as_deref()
                .map_or_else(|| "<stdin>".to_owned(), |p| p.display().to_string());
            eprintln!("error: cannot read `{label}`: {err}");
            return false;
        }
    };

    let json: serde_json::Value = match serde_json::from_str(&source) {
        Ok(val) => val,
        Err(err) => {
            eprintln!("error: {name}: invalid JSON: {err}");
            return false;
        }
    };

    let value = match to_value(&json) {
        Ok(val) => val,
        Err(err) => {
            eprintln!("error: {name}: {err}");
            return false;
        }
    };

    let mode = if args.strict_flick {
        RenderMode::StrictFlick
    } else {
        RenderMode::Fln
    };
    let rendered = if args.compact {
        try_render_text(&value, mode)
    } else {
        try_pretty_text(&value, args.layout.to_layout_options(), mode)
    };

    match rendered {
        Ok(mut text) => {
            text.push('\n');
            write_stdout(&text)
        }
        Err(err) => {
            eprintln!("error: {name}: {err}");
            false
        }
    }
}

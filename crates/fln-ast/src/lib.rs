//! Core AST types, layout-aware Flick-subset parser, and Wadler-Lindig pretty printer for FLN.

pub mod bigint;
pub mod float;
pub mod format;
pub mod parser;
pub mod printer;
#[cfg(feature = "serde")]
mod serde_impl;
pub mod span;
pub mod spanned;
pub mod value;

#[cfg(feature = "serde")]
#[doc(hidden)]
pub use serde_impl::{BIGINT_NEWTYPE, SPANNED_END, SPANNED_NAME, SPANNED_START, SPANNED_VALUE};

pub use bigint::{BigInt, BigIntError};
pub use fln_literals::{NumSuffix, StringStyle};
pub use float::{Float, NonFiniteFloatError};
pub use format::{
    Comment, collect_comments, contains_comments, format_text, format_text_with_limits,
    format_text_with_options,
};
pub use parser::{
    ParseError, ParseLimits, ParseOutput, Parser, parse_spanned, parse_spanned_recover,
    parse_spanned_recover_with_limits, parse_spanned_with_limits, parse_text,
    parse_text_with_limits,
};
pub use printer::{
    DEFAULT_LINE_WIDTH, Doc, FLICK_LINE_WIDTH, LayoutOptions, PageWidth, RenderError, RenderMode,
    pretty_spanned_text, pretty_spanned_text_with_options, pretty_spanned_value, pretty_text,
    pretty_text_with_options, pretty_value, pretty_with_header, render_spanned_text, render_text,
    try_pretty_spanned_text, try_pretty_text, try_render_spanned_text, try_render_text,
    validate_renderable, validate_spanned_renderable,
};
pub use span::{Span, Spanned};
pub use spanned::{SpannedConstructor, SpannedField, SpannedValue, SpannedValueKind};
pub use value::{Constructor, FlnList, FlnRecord, FlnTuple, Value, mk_list, mk_record, mk_tuple};

const _: () = {
    const fn assert_send_sync<T: Send + Sync + 'static>() {}
    assert_send_sync::<BigInt>();
    assert_send_sync::<BigIntError>();
    assert_send_sync::<Comment>();
    assert_send_sync::<Constructor>();
    assert_send_sync::<Doc>();
    assert_send_sync::<Float>();
    assert_send_sync::<LayoutOptions>();
    assert_send_sync::<NonFiniteFloatError>();
    assert_send_sync::<PageWidth>();
    assert_send_sync::<ParseError>();
    assert_send_sync::<ParseLimits>();
    assert_send_sync::<ParseOutput>();
    assert_send_sync::<RenderError>();
    assert_send_sync::<RenderMode>();
    assert_send_sync::<Span>();
    assert_send_sync::<Spanned<String>>();
    assert_send_sync::<SpannedConstructor>();
    assert_send_sync::<SpannedField>();
    assert_send_sync::<SpannedValue>();
    assert_send_sync::<SpannedValueKind>();
    assert_send_sync::<Value>();
};

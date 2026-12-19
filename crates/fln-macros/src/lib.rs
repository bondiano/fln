//! Compile-time FLN literal and derive proc-macros for `fln`.
//!
//! Literal macros (`fln!`, `fln_list!`, `fln_tuple!`, `fln_record!`, `from_fln!`)
//! parse FLN syntax at compile time using `fln-ast` and emit direct AST
//! constructors. Derive macros (`ToFln`, `FromFln`, `FromSpannedFln`) generate
//! typed codecs with support for `#[fln(...)]` attributes.

mod derive;

use fln_ast::{
    Constructor, Value, parse_list_body, parse_record_body, parse_text, parse_tuple_body,
};
use proc_macro::TokenStream;
use proc_macro2::{Literal, Span, TokenStream as TokenStream2};
use quote::quote;
use syn::parse::{Parse, ParseStream};
use syn::{DeriveInput, LitStr, Token, Type, parse_macro_input};

/// Derives `fln::ToFln` for structs and enums.
#[proc_macro_derive(ToFln, attributes(fln))]
pub fn derive_to_fln(input: TokenStream) -> TokenStream {
    let mut parsed = parse_macro_input!(input as DeriveInput);
    match derive::expand_to_fln(&mut parsed) {
        Ok(tokens) => tokens.into(),
        Err(err) => err.to_compile_error().into(),
    }
}

/// Derives `fln::FromFln` for structs and enums.
#[proc_macro_derive(FromFln, attributes(fln))]
pub fn derive_from_fln(input: TokenStream) -> TokenStream {
    let mut parsed = parse_macro_input!(input as DeriveInput);
    match derive::expand_from_fln(&mut parsed, false) {
        Ok(tokens) => tokens.into(),
        Err(err) => err.to_compile_error().into(),
    }
}

/// Derives `fln::FromSpannedFln` for structs and enums (supporting `fln::Spanned<T>` fields).
#[proc_macro_derive(FromSpannedFln, attributes(fln))]
pub fn derive_from_spanned_fln(input: TokenStream) -> TokenStream {
    let mut parsed = parse_macro_input!(input as DeriveInput);
    match derive::expand_from_fln(&mut parsed, true) {
        Ok(tokens) => tokens.into(),
        Err(err) => err.to_compile_error().into(),
    }
}

/// Parses a single FLN expression at compile time and expands to an `fln::Value`.
///
/// Syntax errors fail compilation with the parser diagnostic attached to the
/// string literal span.
///
/// ```text
/// let value = fln::qq::fln!(r#"App.User { name = "Ada"; age = 30 }"#);
/// ```
#[proc_macro]
pub fn fln(input: TokenStream) -> TokenStream {
    let lit = parse_macro_input!(input as LitStr);
    match parse_text("<fln!>", &lit.value()) {
        Ok(value) => lift_value(&value).into(),
        Err(err) => compile_err(lit.span(), &err.to_string()).into(),
    }
}

/// Parses FLN list elements at compile time and expands to `fln::Value::List`.
///
/// Pass comma-separated elements without the enclosing brackets: `fln_list!("1, 2, 3")`.
#[proc_macro]
pub fn fln_list(input: TokenStream) -> TokenStream {
    let lit = parse_macro_input!(input as LitStr);
    match parse_list_body("<fln_list!>", &lit.value()) {
        Ok(value @ Value::List(_)) => lift_value(&value).into(),
        Ok(_) => compile_err(lit.span(), "expected FLN list").into(),
        Err(err) => compile_err(lit.span(), &err.to_string()).into(),
    }
}

/// Parses FLN tuple elements at compile time and expands to `fln::Value::Tuple`.
///
/// Pass a 1-tuple with trailing comma (`fln_tuple!("42,")`) or 2+
/// comma-separated elements (`fln_tuple!("true, 42")`) without outer parentheses.
#[proc_macro]
pub fn fln_tuple(input: TokenStream) -> TokenStream {
    let lit = parse_macro_input!(input as LitStr);
    match parse_tuple_body("<fln_tuple!>", &lit.value()) {
        Ok(value @ Value::Tuple(_)) => lift_value(&value).into(),
        Ok(_) => compile_err(
            lit.span(),
            "tuples require a trailing comma for 1 element (`x,`) or at least 2 comma-separated elements",
        )
        .into(),
        Err(err) => compile_err(lit.span(), &err.to_string()).into(),
    }
}

/// Parses FLN record fields at compile time and expands to `fln::Value::Record`.
///
/// Pass `;`-separated or layout-aligned fields without the enclosing braces:
/// `fln_record!(r#"host = "localhost"; port = 8080"#)`.
#[proc_macro]
pub fn fln_record(input: TokenStream) -> TokenStream {
    let lit = parse_macro_input!(input as LitStr);
    match parse_record_body("<fln_record!>", &lit.value()) {
        Ok(value @ Value::Record(_)) => lift_value(&value).into(),
        Ok(_) => compile_err(lit.span(), "expected FLN record").into(),
        Err(err) => compile_err(lit.span(), &err.to_string()).into(),
    }
}

struct FromFlnInput {
    target_type: Option<Type>,
    source: LitStr,
}

impl Parse for FromFlnInput {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        if input.peek(LitStr) {
            let source = input.parse::<LitStr>()?;
            let _ = input.parse::<Option<Token![,]>>()?;
            return Ok(Self {
                target_type: None,
                source,
            });
        }
        let target_type = input.parse::<Type>()?;
        let _comma = input.parse::<Token![,]>()?;
        let source = input.parse::<LitStr>()?;
        let _ = input.parse::<Option<Token![,]>>()?;
        Ok(Self {
            target_type: Some(target_type),
            source,
        })
    }
}

/// Parses FLN syntax at compile time and decodes it through `fln::FromFln`.
///
/// Accepts either `from_fln!(r#"..."#)` (inferring the target type from context)
/// or `from_fln!(TargetType, r#"..."#)`, returning `fln::DecodeResult<TargetType>`.
#[proc_macro]
pub fn from_fln(input: TokenStream) -> TokenStream {
    let parsed = parse_macro_input!(input as FromFlnInput);
    match parse_text("<from_fln!>", &parsed.source.value()) {
        Ok(value) => {
            let ast = lift_value(&value);
            let expanded = if let Some(ty) = parsed.target_type {
                quote! { ::fln::from_fln::<#ty>(&#ast) }
            } else {
                quote! { ::fln::from_fln(&#ast) }
            };
            expanded.into()
        }
        Err(err) => compile_err(parsed.source.span(), &err.to_string()).into(),
    }
}

fn compile_err(span: Span, msg: &str) -> TokenStream2 {
    syn::Error::new(span, msg).to_compile_error()
}

fn lift_value(value: &Value) -> TokenStream2 {
    match value {
        Value::Unit => quote! { ::fln::Value::Unit },
        Value::Bool(b) => quote! { ::fln::Value::Bool(#b) },
        Value::Int(i) => {
            let lit = Literal::i128_suffixed(*i);
            quote! { ::fln::Value::Int(#lit) }
        }
        Value::BigInt(big) => {
            if let Some(i) = big.to_i128() {
                let lit = Literal::i128_suffixed(i);
                quote! { ::fln::Value::BigInt(::fln::BigInt::from(#lit)) }
            } else {
                let decimal = big.as_str();
                quote! { ::fln::Value::BigInt(::fln::BigInt::__from_macro_decimal(#decimal)) }
            }
        }
        Value::Float(f) => {
            let raw = f.into_inner();
            let expr = if raw.is_nan() {
                quote! { ::core::primitive::f64::NAN }
            } else if raw.is_infinite() {
                if raw.is_sign_positive() {
                    quote! { ::core::primitive::f64::INFINITY }
                } else {
                    quote! { ::core::primitive::f64::NEG_INFINITY }
                }
            } else {
                let lit = Literal::f64_suffixed(raw);
                quote! { #lit }
            };
            quote! { ::fln::Value::floating(#expr) }
        }
        Value::Char(ch) => quote! { ::fln::Value::Char(#ch) },
        Value::String(s) => quote! { ::fln::Value::string(#s) },
        Value::Tuple(items) => {
            if items.is_empty() {
                quote! { ::fln::Value::Tuple(::std::vec::Vec::new()) }
            } else {
                let lifted = items.iter().map(lift_value);
                quote! { ::fln::Value::Tuple(::std::vec![ #(#lifted),* ]) }
            }
        }
        Value::List(items) => {
            if items.is_empty() {
                quote! { ::fln::Value::List(::std::vec::Vec::new()) }
            } else {
                let lifted = items.iter().map(lift_value);
                quote! { ::fln::Value::List(::std::vec![ #(#lifted),* ]) }
            }
        }
        Value::Record(fields) => {
            if fields.is_empty() {
                quote! { ::fln::Value::Record(::std::collections::BTreeMap::new()) }
            } else {
                let lifted = fields.iter().map(|(k, v)| {
                    let lv = lift_value(v);
                    quote! { (::std::string::String::from(#k), #lv) }
                });
                quote! { ::fln::Value::Record(::std::collections::BTreeMap::from([ #(#lifted),* ])) }
            }
        }
        Value::Constructor(Constructor { path, name, args }) => {
            let lifted_args = args.iter().map(lift_value);
            if path.is_empty() {
                if args.is_empty() {
                    quote! { ::fln::Value::unit_constructor(#name) }
                } else {
                    quote! { ::fln::Value::constructor(#name, [ #(#lifted_args),* ]) }
                }
            } else {
                quote! {
                    ::fln::Value::qualified_constructor(
                        [ #(#path),* ],
                        #name,
                        [ #(#lifted_args),* ],
                    )
                }
            }
        }
    }
}

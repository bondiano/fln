//! `#[derive(ToFln)]`, `#[derive(FromFln)]`, and `#[derive(FromSpannedFln)]` implementation.

use fln_literals::{is_valid_con, is_valid_module_name, is_valid_record_field};
use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote};
use syn::punctuated::Punctuated;
use syn::{
    Attribute, Data, DeriveInput, ExprPath, Fields, FieldsNamed, Ident, Index, LitStr, Token,
    Variant,
};

#[derive(Default)]
struct ContainerAttrs {
    deny_unknown_fields: bool,
    constructor: Option<String>,
    module: Vec<String>,
    rename_all: Option<RenameRule>,
}

#[derive(Default)]
struct FieldAttrs {
    rename: Option<String>,
    default: FieldDefault,
    skip_if: Option<ExprPath>,
    flatten: bool,
}

#[derive(Default)]
enum FieldDefault {
    #[default]
    None,
    Trait,
    Func(ExprPath),
}

#[derive(Default)]
struct VariantAttrs {
    rename: Option<String>,
}

#[derive(Clone, Copy)]
enum RenameRule {
    Snake,
    Camel,
    Pascal,
}

impl RenameRule {
    fn parse(s: &str, span: Span) -> syn::Result<Self> {
        match s {
            "snake_case" => Ok(Self::Snake),
            "camelCase" => Ok(Self::Camel),
            "PascalCase" => Ok(Self::Pascal),
            _ => Err(syn::Error::new(
                span,
                format!(
                    "unsupported `rename_all` rule `{s}`; expected `snake_case`, `camelCase`, or `PascalCase`"
                ),
            )),
        }
    }

    fn apply(self, name: &str) -> String {
        match self {
            Self::Snake => to_snake_case(name),
            Self::Camel => to_camel_case(name),
            Self::Pascal => to_pascal_case(name),
        }
    }
}

pub(crate) fn expand_to_fln(input: &DeriveInput) -> syn::Result<TokenStream> {
    let attrs = parse_container_attrs(&input.attrs, matches!(input.data, Data::Enum(_)))?;
    let name = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();

    let body = match &input.data {
        Data::Struct(data) => expand_to_fln_struct(name, &data.fields, &attrs)?,
        Data::Enum(data) => expand_to_fln_enum(&data.variants, &attrs)?,
        Data::Union(_) => {
            return Err(syn::Error::new(
                input.ident.span(),
                "`ToFln` cannot be derived for unions",
            ));
        }
    };

    Ok(quote! {
        #[automatically_derived]
        impl #impl_generics ::fln::ToFln for #name #ty_generics #where_clause {
            fn to_fln(&self) -> ::fln::Value {
                #body
            }
        }
    })
}

pub(crate) fn expand_from_fln(input: &DeriveInput, spanned: bool) -> syn::Result<TokenStream> {
    let attrs = parse_container_attrs(&input.attrs, matches!(input.data, Data::Enum(_)))?;
    let name = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();

    let body = match &input.data {
        Data::Struct(data) => expand_from_fln_struct(name, &data.fields, &attrs, spanned)?,
        Data::Enum(data) => expand_from_fln_enum(&data.variants, &attrs, spanned)?,
        Data::Union(_) => {
            let trait_name = if spanned { "FromSpannedFln" } else { "FromFln" };
            return Err(syn::Error::new(
                input.ident.span(),
                format!("`{trait_name}` cannot be derived for unions"),
            ));
        }
    };

    if spanned {
        Ok(quote! {
            #[automatically_derived]
            impl #impl_generics ::fln::FromSpannedFln for #name #ty_generics #where_clause {
                fn parse_spanned_fln(value: &::fln::SpannedValue) -> ::fln::DecodeResult<Self> {
                    #body
                }
            }
        })
    } else {
        Ok(quote! {
            #[automatically_derived]
            impl #impl_generics ::fln::FromFln for #name #ty_generics #where_clause {
                fn parse_fln(value: &::fln::Value) -> ::fln::DecodeResult<Self> {
                    #body
                }
            }
        })
    }
}

fn expand_to_fln_struct(
    ident: &Ident,
    fields: &Fields,
    attrs: &ContainerAttrs,
) -> syn::Result<TokenStream> {
    let module = &attrs.module;
    match fields {
        Fields::Named(named) => {
            let rec = expand_to_fln_named_fields(named, attrs, true)?;
            if let Some(con) = &attrs.constructor {
                let args = quote! { [#rec] };
                Ok(emit_to_fln_con(module, con, &args))
            } else {
                Ok(rec)
            }
        }
        Fields::Unnamed(unnamed) => {
            let con = attrs
                .constructor
                .clone()
                .unwrap_or_else(|| ident.to_string());
            validate_con_name(&con, ident.span())?;
            let elems: Vec<TokenStream> = (0..unnamed.unnamed.len())
                .map(|i| {
                    let idx = Index::from(i);
                    quote! { ::fln::ToFln::to_fln(&self.#idx) }
                })
                .collect();
            let args = quote! { [#(#elems),*] };
            Ok(emit_to_fln_con(module, &con, &args))
        }
        Fields::Unit => {
            let con = attrs
                .constructor
                .clone()
                .unwrap_or_else(|| ident.to_string());
            validate_con_name(&con, ident.span())?;
            let args = quote! { [] };
            Ok(emit_to_fln_con(module, &con, &args))
        }
    }
}

fn expand_to_fln_enum(
    variants: &Punctuated<Variant, Token![,]>,
    attrs: &ContainerAttrs,
) -> syn::Result<TokenStream> {
    let module = &attrs.module;
    let mut arms = Vec::with_capacity(variants.len());
    for variant in variants {
        let v_ident = &variant.ident;
        let v_attrs = parse_variant_attrs(&variant.attrs)?;
        let con_name = v_attrs.rename.unwrap_or_else(|| v_ident.to_string());
        validate_con_name(&con_name, v_ident.span())?;
        let arm = match &variant.fields {
            Fields::Unit => {
                let args = quote! { [] };
                let expr = emit_to_fln_con(module, &con_name, &args);
                quote! { Self::#v_ident => #expr, }
            }
            Fields::Unnamed(unnamed) => {
                let bindings: Vec<Ident> = (0..unnamed.unnamed.len())
                    .map(|i| format_ident!("__f{i}"))
                    .collect();
                let elems: Vec<TokenStream> = bindings
                    .iter()
                    .map(|b| quote! { ::fln::ToFln::to_fln(#b) })
                    .collect();
                let args = quote! { [#(#elems),*] };
                let expr = emit_to_fln_con(module, &con_name, &args);
                quote! { Self::#v_ident(#(#bindings),*) => #expr, }
            }
            Fields::Named(named) => {
                let bindings: Vec<&Ident> = named
                    .named
                    .iter()
                    .map(|f| f.ident.as_ref().expect("named field"))
                    .collect();
                let rec = expand_to_fln_named_fields(named, attrs, false)?;
                let args = quote! { [#rec] };
                let expr = emit_to_fln_con(module, &con_name, &args);
                quote! { Self::#v_ident { #(#bindings),* } => #expr, }
            }
        };
        arms.push(arm);
    }
    Ok(quote! {
        match self {
            #(#arms)*
        }
    })
}

fn expand_to_fln_named_fields(
    named: &FieldsNamed,
    container: &ContainerAttrs,
    use_self: bool,
) -> syn::Result<TokenStream> {
    let mut stmts = Vec::with_capacity(named.named.len());
    for field in &named.named {
        let f_ident = field.ident.as_ref().expect("named field");
        let f_attrs = parse_field_attrs(&field.attrs, f_ident.span())?;
        let val_expr = if use_self {
            quote! { &self.#f_ident }
        } else {
            quote! { #f_ident }
        };
        if f_attrs.flatten {
            let merge = quote! {
                ::fln::codec::flatten_into_record(&mut __fields, ::fln::ToFln::to_fln(#val_expr));
            };
            if let Some(skip_fn) = f_attrs.skip_if {
                stmts.push(quote! {
                    if !#skip_fn(#val_expr) {
                        #merge
                    }
                });
            } else {
                stmts.push(merge);
            }
            continue;
        }
        let fln_name = resolve_field_name(f_ident, &f_attrs, container.rename_all)?;
        if let Some(skip_fn) = f_attrs.skip_if {
            stmts.push(quote! {
                if !#skip_fn(#val_expr) {
                    __fields.insert(
                        ::std::string::String::from(#fln_name),
                        ::fln::ToFln::to_fln(#val_expr),
                    );
                }
            });
        } else {
            stmts.push(quote! {
                __fields.insert(
                    ::std::string::String::from(#fln_name),
                    ::fln::ToFln::to_fln(#val_expr),
                );
            });
        }
    }
    Ok(quote! {
        {
            let mut __fields = ::std::collections::BTreeMap::new();
            #(#stmts)*
            ::fln::Value::Record(__fields)
        }
    })
}

fn emit_to_fln_con(module: &[String], con: &str, args: &TokenStream) -> TokenStream {
    if module.is_empty() {
        quote! { ::fln::Value::constructor(#con, #args) }
    } else {
        quote! { ::fln::Value::qualified_constructor([#(#module),*], #con, #args) }
    }
}

fn expand_from_fln_struct(
    ident: &Ident,
    fields: &Fields,
    attrs: &ContainerAttrs,
    spanned: bool,
) -> syn::Result<TokenStream> {
    let module = &attrs.module;
    let self_ctor = quote! { Self };
    match fields {
        Fields::Named(named) => {
            if let Some(con) = &attrs.constructor {
                let target = quote! { __body };
                let inner_rec =
                    expand_from_fln_named_fields(&self_ctor, named, attrs, spanned, &target)?;
                let body = quote! {
                    match __args {
                        [__body] => #inner_rec,
                        _ => ::core::result::Result::Err(::fln::DecodeError::new(
                            ::std::format!("`{}` expects exactly 1 record argument", #con)
                        )),
                    }
                };
                Ok(emit_match_con(module, con, spanned, &body))
            } else {
                let target = quote! { value };
                expand_from_fln_named_fields(&self_ctor, named, attrs, spanned, &target)
            }
        }
        Fields::Unnamed(unnamed) => {
            let con = attrs
                .constructor
                .clone()
                .unwrap_or_else(|| ident.to_string());
            validate_con_name(&con, ident.span())?;
            let count = unnamed.unnamed.len();
            let parse_args = expand_from_fln_tuple_args(&self_ctor, count, &con, spanned);
            Ok(emit_match_con(module, &con, spanned, &parse_args))
        }
        Fields::Unit => {
            let con = attrs
                .constructor
                .clone()
                .unwrap_or_else(|| ident.to_string());
            validate_con_name(&con, ident.span())?;
            let body = quote! {
                if __args.is_empty() {
                    ::core::result::Result::Ok(Self)
                } else {
                    ::core::result::Result::Err(::fln::DecodeError::new(
                        ::std::format!("`{}` takes no arguments", #con)
                    ))
                }
            };
            Ok(emit_match_con(module, &con, spanned, &body))
        }
    }
}

fn expand_from_fln_enum(
    variants: &Punctuated<Variant, Token![,]>,
    attrs: &ContainerAttrs,
    spanned: bool,
) -> syn::Result<TokenStream> {
    if variants.is_empty() {
        return Ok(quote! {
            ::core::result::Result::Err(::fln::DecodeError::new("cannot decode uninhabited enum"))
        });
    }
    let module = &attrs.module;
    let mut branches = Vec::with_capacity(variants.len());
    for variant in variants {
        let v_ident = &variant.ident;
        let v_attrs = parse_variant_attrs(&variant.attrs)?;
        let con_name = v_attrs.rename.unwrap_or_else(|| v_ident.to_string());
        validate_con_name(&con_name, v_ident.span())?;
        let variant_ctor = quote! { Self::#v_ident };
        let branch = match &variant.fields {
            Fields::Unit => {
                let body = quote! {
                    if __args.is_empty() {
                        ::core::result::Result::Ok(Self::#v_ident)
                    } else {
                        ::core::result::Result::Err(::fln::DecodeError::new(
                            ::std::format!("`{}` takes no arguments", #con_name)
                        ))
                    }
                };
                emit_match_con(module, &con_name, spanned, &body)
            }
            Fields::Unnamed(unnamed) => {
                let count = unnamed.unnamed.len();
                let parse_args =
                    expand_from_fln_tuple_args(&variant_ctor, count, &con_name, spanned);
                emit_match_con(module, &con_name, spanned, &parse_args)
            }
            Fields::Named(named) => {
                let target = quote! { __body };
                let inner_rec =
                    expand_from_fln_named_fields(&variant_ctor, named, attrs, spanned, &target)?;
                let body = quote! {
                    match __args {
                        [__body] => #inner_rec,
                        _ => ::core::result::Result::Err(::fln::DecodeError::new(
                            ::std::format!("`{}` expects exactly 1 record argument", #con_name)
                        )),
                    }
                };
                emit_match_con(module, &con_name, spanned, &body)
            }
        };
        branches.push(branch);
    }

    let mut iter = branches.into_iter().rev();
    let mut expr = iter.next().expect("non-empty enum");
    for branch in iter {
        expr = quote! {
            ::fln::alt(#branch, || #expr)
        };
    }
    Ok(expr)
}

fn expand_from_fln_tuple_args(
    ctor: &TokenStream,
    count: usize,
    con_name: &str,
    spanned: bool,
) -> TokenStream {
    let bindings: Vec<Ident> = (0..count).map(|i| format_ident!("__a{i}")).collect();
    let decoded: Vec<TokenStream> = bindings
        .iter()
        .enumerate()
        .map(|(i, b)| {
            if spanned {
                quote! { ::fln::from_spanned_fln(#b).map_err(|e| e.in_arg(#i))? }
            } else {
                quote! { ::fln::from_fln(#b).map_err(|e| e.in_arg(#i))? }
            }
        })
        .collect();
    quote! {
        match __args {
            [#(#bindings),*] => ::core::result::Result::Ok(#ctor(#(#decoded),*)),
            _ => ::core::result::Result::Err(::fln::DecodeError::new(
                ::std::format!("`{}` expects exactly {} arguments", #con_name, #count)
            )),
        }
    }
}

fn expand_from_fln_named_fields(
    ctor: &TokenStream,
    named: &FieldsNamed,
    container: &ContainerAttrs,
    spanned: bool,
    target_ident: &TokenStream,
) -> syn::Result<TokenStream> {
    let mut direct_stmts = Vec::new();
    let mut flatten_stmts = Vec::new();
    let mut field_assigns = Vec::with_capacity(named.named.len());

    for (idx, field) in named.named.iter().enumerate() {
        let f_ident = field.ident.as_ref().expect("named field");
        let f_attrs = parse_field_attrs(&field.attrs, f_ident.span())?;
        let binding = format_ident!("__field_{idx}");
        if f_attrs.flatten {
            if container.deny_unknown_fields {
                return Err(syn::Error::new(
                    f_ident.span(),
                    "`#[fln(deny_unknown_fields)]` cannot be combined with `#[fln(flatten)]`; apply `deny_unknown_fields` to the flattened struct instead",
                ));
            }
            let decode_expr = if spanned {
                quote! { ::fln::from_spanned_fln(&__rest)? }
            } else {
                quote! { ::fln::from_fln(&__rest)? }
            };
            flatten_stmts.push(quote! { let #binding = #decode_expr; });
        } else {
            let fln_name = resolve_field_name(f_ident, &f_attrs, container.rename_all)?;
            let decode_expr = match f_attrs.default {
                FieldDefault::None => quote! { __dec.field(#fln_name)? },
                FieldDefault::Trait => quote! { __dec.field_or_default(#fln_name)? },
                FieldDefault::Func(func) => quote! { __dec.field_or_else(#fln_name, #func)? },
            };
            direct_stmts.push(quote! { let #binding = #decode_expr; });
        }
        field_assigns.push(quote! { #f_ident: #binding });
    }

    let rest_binding = if flatten_stmts.is_empty() {
        quote! {}
    } else {
        quote! { let __rest = __dec.remaining_record(); }
    };

    let finish = if container.deny_unknown_fields {
        quote! { __dec.finish()?; }
    } else {
        quote! {}
    };

    if spanned {
        Ok(quote! {
            ::fln::with_spanned_record(#target_ident, |__fields, __span| {
                let mut __dec = ::fln::SpannedRecordDecoder::new(__fields, __span);
                #(#direct_stmts)*
                #rest_binding
                #(#flatten_stmts)*
                #finish
                ::core::result::Result::Ok(#ctor {
                    #(#field_assigns,)*
                })
            })
        })
    } else {
        Ok(quote! {
            ::fln::with_record(#target_ident, |__rec| {
                let mut __dec = ::fln::RecordDecoder::new(__rec);
                #(#direct_stmts)*
                #rest_binding
                #(#flatten_stmts)*
                #finish
                ::core::result::Result::Ok(#ctor {
                    #(#field_assigns,)*
                })
            })
        })
    }
}

fn emit_match_con(module: &[String], con: &str, spanned: bool, body: &TokenStream) -> TokenStream {
    if spanned {
        quote! {
            ::fln::with_spanned_qualified_constructor(&[#(#module),*], #con, value, |__args| {
                #body
            })
        }
    } else {
        quote! {
            ::fln::with_qualified_constructor(&[#(#module),*], #con, value, |__args| {
                #body
            })
        }
    }
}

fn parse_container_attrs(attrs: &[Attribute], is_enum: bool) -> syn::Result<ContainerAttrs> {
    let mut out = ContainerAttrs::default();
    for attr in attrs {
        if !attr.path().is_ident("fln") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("deny_unknown_fields") {
                out.deny_unknown_fields = true;
                return Ok(());
            }
            if meta.path.is_ident("constructor") {
                if is_enum {
                    return Err(meta.error("`constructor` attribute applies to structs, not enums"));
                }
                let lit: LitStr = meta.value()?.parse()?;
                let val = lit.value();
                validate_con_name(&val, lit.span())?;
                out.constructor = Some(val);
                return Ok(());
            }
            if meta.path.is_ident("module") {
                let lit: LitStr = meta.value()?.parse()?;
                let val = lit.value();
                if !is_valid_module_name(&val) {
                    return Err(syn::Error::new(
                        lit.span(),
                        format!("`{val}` is not a valid Flick module path (e.g. `App.Config`)"),
                    ));
                }
                out.module = val.split('.').map(str::to_owned).collect();
                return Ok(());
            }
            if meta.path.is_ident("rename_all") {
                let lit: LitStr = meta.value()?.parse()?;
                out.rename_all = Some(RenameRule::parse(&lit.value(), lit.span())?);
                return Ok(());
            }
            Err(meta.error("unknown `#[fln(...)]` container attribute"))
        })?;
    }
    Ok(out)
}

fn parse_field_attrs(attrs: &[Attribute], field_span: Span) -> syn::Result<FieldAttrs> {
    let mut out = FieldAttrs::default();
    for attr in attrs {
        if !attr.path().is_ident("fln") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("rename") {
                let lit: LitStr = meta.value()?.parse()?;
                out.rename = Some(lit.value());
                return Ok(());
            }
            if meta.path.is_ident("default") {
                if meta.input.peek(Token![=]) {
                    let lit: LitStr = meta.value()?.parse()?;
                    let path: ExprPath = lit.parse()?;
                    out.default = FieldDefault::Func(path);
                } else {
                    out.default = FieldDefault::Trait;
                }
                return Ok(());
            }
            if meta.path.is_ident("skip_if") || meta.path.is_ident("skip_serializing_if") {
                let lit: LitStr = meta.value()?.parse()?;
                let path: ExprPath = lit.parse()?;
                out.skip_if = Some(path);
                return Ok(());
            }
            if meta.path.is_ident("flatten") {
                out.flatten = true;
                return Ok(());
            }
            Err(meta.error("unknown `#[fln(...)]` field attribute"))
        })?;
    }
    if out.flatten && (out.rename.is_some() || !matches!(out.default, FieldDefault::None)) {
        return Err(syn::Error::new(
            field_span,
            "`#[fln(flatten)]` cannot be combined with `rename` or `default`",
        ));
    }
    Ok(out)
}

fn parse_variant_attrs(attrs: &[Attribute]) -> syn::Result<VariantAttrs> {
    let mut out = VariantAttrs::default();
    for attr in attrs {
        if !attr.path().is_ident("fln") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("rename") {
                let lit: LitStr = meta.value()?.parse()?;
                out.rename = Some(lit.value());
                return Ok(());
            }
            Err(meta.error("unknown `#[fln(...)]` variant attribute"))
        })?;
    }
    Ok(out)
}

fn resolve_field_name(
    ident: &Ident,
    attrs: &FieldAttrs,
    rename_all: Option<RenameRule>,
) -> syn::Result<String> {
    let raw = ident.to_string();
    let stripped = raw.strip_prefix("r#").unwrap_or(&raw);
    let name = if let Some(explicit) = &attrs.rename {
        explicit.clone()
    } else if let Some(rule) = rename_all {
        rule.apply(stripped)
    } else {
        stripped.to_owned()
    };
    if !is_valid_record_field(&name) {
        return Err(syn::Error::new(
            ident.span(),
            format!("`{name}` is not a valid Flick record field label"),
        ));
    }
    Ok(name)
}

fn validate_con_name(name: &str, span: Span) -> syn::Result<()> {
    if is_valid_con(name) {
        Ok(())
    } else {
        Err(syn::Error::new(
            span,
            format!("`{name}` is not a valid uppercase Flick constructor name"),
        ))
    }
}

fn to_snake_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    let mut prev_is_lower = false;
    for ch in s.chars() {
        if ch.is_ascii_uppercase() {
            if prev_is_lower {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
            prev_is_lower = false;
        } else {
            out.push(ch);
            prev_is_lower = ch.is_ascii_lowercase() || ch.is_ascii_digit();
        }
    }
    out
}

fn to_camel_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut upper_next = false;
    for (idx, ch) in s.chars().enumerate() {
        if ch == '_' {
            upper_next = !out.is_empty();
        } else if upper_next {
            out.push(ch.to_ascii_uppercase());
            upper_next = false;
        } else if idx == 0 {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn to_pascal_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut upper_next = true;
    for ch in s.chars() {
        if ch == '_' {
            upper_next = true;
        } else if upper_next {
            out.push(ch.to_ascii_uppercase());
            upper_next = false;
        } else {
            out.push(ch);
        }
    }
    out
}

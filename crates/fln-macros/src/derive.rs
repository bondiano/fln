//! `#[derive(ToFln)]`, `#[derive(FromFln)]`, and `#[derive(FromSpannedFln)]` implementation.

use std::collections::HashSet;

use fln_literals::{is_valid_con, is_valid_module_name, is_valid_record_field};
use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote};
use syn::punctuated::Punctuated;
use syn::{
    Attribute, Data, DeriveInput, ExprPath, Fields, FieldsNamed, FieldsUnnamed, GenericArgument,
    Generics, Ident, Index, LitStr, Path, PathArguments, Token, Type, Variant, WherePredicate,
};

#[derive(Default)]
struct ContainerAttrs {
    deny_unknown_fields: bool,
    constructor: Option<String>,
    module: Vec<String>,
    module_span: Option<Span>,
    rename_all: Option<RenameRule>,
    transparent: bool,
    transparent_span: Option<Span>,
    crate_path: Option<Path>,
}

impl ContainerAttrs {
    fn krate(&self) -> TokenStream {
        if let Some(path) = &self.crate_path {
            quote! { #path }
        } else {
            quote! { ::fln }
        }
    }
}

#[derive(Default)]
struct FieldAttrs {
    rename: Option<(String, Span)>,
    aliases: Vec<(String, Span)>,
    default: FieldDefault,
    default_seen: bool,
    skip: bool,
    skip_if: Option<ExprPath>,
    flatten: bool,
    with: Option<Path>,
}

#[derive(Default)]
enum FieldDefault {
    #[default]
    None,
    Trait,
    Func(ExprPath),
}

impl FieldDefault {
    fn expr(&self) -> TokenStream {
        match self {
            Self::None | Self::Trait => quote! { ::core::default::Default::default() },
            Self::Func(func) => quote! { #func() },
        }
    }
}

#[derive(Default)]
struct VariantAttrs {
    rename: Option<(String, Span)>,
    aliases: Vec<(String, Span)>,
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum DecodeMode {
    Unspanned,
    Spanned,
}

impl DecodeMode {
    const fn is_spanned(self) -> bool {
        matches!(self, Self::Spanned)
    }

    fn trait_path(self, krate: &TokenStream) -> TokenStream {
        match self {
            Self::Unspanned => quote! { #krate::FromFln },
            Self::Spanned => quote! { #krate::FromSpannedFln },
        }
    }

    fn parse_fn(self, krate: &TokenStream) -> TokenStream {
        match self {
            Self::Unspanned => quote! { #krate::from_fln },
            Self::Spanned => quote! { #krate::from_spanned_fln },
        }
    }

    fn parse_all_fn(self, krate: &TokenStream) -> TokenStream {
        match self {
            Self::Unspanned => quote! { #krate::from_fln_all },
            Self::Spanned => quote! { #krate::from_spanned_fln_all },
        }
    }

    fn flatten_trait_path(self, krate: &TokenStream) -> TokenStream {
        match self {
            Self::Unspanned => quote! { #krate::FlattenFromFln },
            Self::Spanned => quote! { #krate::FlattenFromSpannedFln },
        }
    }

    fn flatten_parse_fn(self, krate: &TokenStream, ty: &Type) -> TokenStream {
        match self {
            Self::Unspanned => quote! { <#ty as #krate::FlattenFromFln>::parse_flattened },
            Self::Spanned => {
                quote! { <#ty as #krate::FlattenFromSpannedFln>::parse_flattened_spanned }
            }
        }
    }

    fn flatten_parse_all_fn(self, krate: &TokenStream, ty: &Type) -> TokenStream {
        match self {
            Self::Unspanned => quote! { <#ty as #krate::FlattenFromFln>::parse_flattened_all },
            Self::Spanned => {
                quote! { <#ty as #krate::FlattenFromSpannedFln>::parse_flattened_spanned_all }
            }
        }
    }

    fn with_parse_fn(self, with_mod: &Path) -> TokenStream {
        match self {
            Self::Unspanned => quote! { #with_mod::parse_fln },
            Self::Spanned => quote! { #with_mod::parse_spanned_fln },
        }
    }
}

pub(crate) fn expand_to_fln(input: &mut DeriveInput) -> syn::Result<TokenStream> {
    let is_enum = matches!(input.data, Data::Enum(_));
    let attrs = parse_container_attrs(&input.attrs, is_enum)?;
    let krate = attrs.krate();
    let trait_path = quote! { #krate::ToFln };
    let flatten_trait_path = quote! { #krate::FlattenToFln };
    add_trait_bounds(
        &mut input.generics,
        &input.data,
        &trait_path,
        &flatten_trait_path,
        false,
    )?;
    let name = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();

    let (body, flatten_impl) = match &input.data {
        Data::Struct(data) => {
            let body = expand_to_fln_struct(name, &data.fields, &attrs, &krate)?;
            let flatten_impl = if !attrs.transparent
                && attrs.constructor.is_none()
                && attrs.module.is_empty()
                && let Fields::Named(named) = &data.fields
            {
                let stmts =
                    expand_to_fln_named_stmts(named, &attrs, None, &quote! { __target }, &krate)?;
                quote! {
                    #[automatically_derived]
                    impl #impl_generics #krate::FlattenToFln for #name #ty_generics #where_clause {
                        #[allow(unused_variables)]
                        fn flatten_into_record(&self, __target: &mut #krate::FlnRecord) {
                            #(#stmts)*
                        }
                    }
                }
            } else {
                quote! {}
            };
            (body, flatten_impl)
        }
        Data::Enum(data) => (
            expand_to_fln_enum(&data.variants, &attrs, &krate)?,
            quote! {},
        ),
        Data::Union(_) => {
            return Err(syn::Error::new(
                input.ident.span(),
                "`ToFln` cannot be derived for unions",
            ));
        }
    };

    Ok(quote! {
        #[automatically_derived]
        impl #impl_generics #krate::ToFln for #name #ty_generics #where_clause {
            #[allow(unused_mut)]
            fn to_fln(&self) -> #krate::Value {
                #body
            }
        }
        #flatten_impl
    })
}

pub(crate) fn expand_from_fln(input: &mut DeriveInput, spanned: bool) -> syn::Result<TokenStream> {
    let mode = if spanned {
        DecodeMode::Spanned
    } else {
        DecodeMode::Unspanned
    };
    let is_enum = matches!(input.data, Data::Enum(_));
    let attrs = parse_container_attrs(&input.attrs, is_enum)?;
    let krate = attrs.krate();
    let trait_path = mode.trait_path(&krate);
    let flatten_trait_path = mode.flatten_trait_path(&krate);
    add_trait_bounds(
        &mut input.generics,
        &input.data,
        &trait_path,
        &flatten_trait_path,
        true,
    )?;
    let name = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();

    let (body, body_all, flatten_impl) = match &input.data {
        Data::Struct(data) => {
            let body = expand_from_fln_struct(name, &data.fields, &attrs, mode, false, &krate)?;
            let body_all = expand_from_fln_struct(name, &data.fields, &attrs, mode, true, &krate)?;
            let flatten_impl = if !attrs.transparent
                && attrs.constructor.is_none()
                && attrs.module.is_empty()
                && let Fields::Named(named) = &data.fields
            {
                emit_flatten_from_impl(
                    name,
                    &impl_generics,
                    &ty_generics,
                    where_clause,
                    named,
                    &attrs,
                    mode,
                    &krate,
                )?
            } else {
                quote! {}
            };
            (body, body_all, flatten_impl)
        }
        Data::Enum(data) => (
            expand_from_fln_enum(&data.variants, &attrs, mode, false, &krate)?,
            expand_from_fln_enum(&data.variants, &attrs, mode, true, &krate)?,
            quote! {},
        ),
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
            impl #impl_generics #krate::FromSpannedFln for #name #ty_generics #where_clause {
                #[allow(unused_mut, unused_variables)]
                fn parse_spanned_fln(value: &#krate::SpannedValue) -> #krate::DecodeResult<Self> {
                    #body
                }

                #[allow(unused_mut, unused_variables)]
                fn parse_spanned_fln_all(
                    value: &#krate::SpannedValue,
                ) -> ::core::result::Result<Self, #krate::DecodeErrors> {
                    #body_all
                }
            }
            #flatten_impl
        })
    } else {
        Ok(quote! {
            #[automatically_derived]
            impl #impl_generics #krate::FromFln for #name #ty_generics #where_clause {
                #[allow(unused_mut, unused_variables)]
                fn parse_fln(value: &#krate::Value) -> #krate::DecodeResult<Self> {
                    #body
                }

                #[allow(unused_mut, unused_variables)]
                fn parse_fln_all(
                    value: &#krate::Value,
                ) -> ::core::result::Result<Self, #krate::DecodeErrors> {
                    #body_all
                }
            }
            #flatten_impl
        })
    }
}

fn add_trait_bounds(
    generics: &mut Generics,
    data: &Data,
    trait_path: &TokenStream,
    flatten_trait_path: &TokenStream,
    include_defaults: bool,
) -> syn::Result<()> {
    let param_names: HashSet<String> = generics
        .type_params()
        .map(|tp| tp.ident.to_string())
        .collect();
    if param_names.is_empty() {
        return Ok(());
    }

    let mut used = HashSet::new();
    let mut flatten_tys: Vec<&Type> = Vec::new();
    let mut default_tys: Vec<&Type> = Vec::new();
    match data {
        Data::Struct(s) => collect_fields_bounds(
            &s.fields,
            &param_names,
            &mut used,
            &mut flatten_tys,
            &mut default_tys,
            include_defaults,
        )?,
        Data::Enum(e) => {
            for variant in &e.variants {
                collect_fields_bounds(
                    &variant.fields,
                    &param_names,
                    &mut used,
                    &mut flatten_tys,
                    &mut default_tys,
                    include_defaults,
                )?;
            }
        }
        Data::Union(_) => {}
    }

    if used.is_empty() && flatten_tys.is_empty() && default_tys.is_empty() {
        return Ok(());
    }

    let mut predicates: Vec<WherePredicate> = generics
        .type_params()
        .filter(|tp| used.contains(&tp.ident.to_string()))
        .map(|tp| {
            let ident = &tp.ident;
            syn::parse2::<WherePredicate>(quote! { #ident: #trait_path })
        })
        .collect::<syn::Result<_>>()?;

    for ty in flatten_tys {
        predicates.push(syn::parse2::<WherePredicate>(
            quote! { #ty: #flatten_trait_path },
        )?);
    }
    for ty in default_tys {
        predicates.push(syn::parse2::<WherePredicate>(
            quote! { #ty: ::core::default::Default },
        )?);
    }

    let where_clause = generics.make_where_clause();
    for pred in predicates {
        where_clause.predicates.push(pred);
    }
    Ok(())
}

fn collect_fields_bounds<'a>(
    fields: &'a Fields,
    param_names: &HashSet<String>,
    used: &mut HashSet<String>,
    flatten_tys: &mut Vec<&'a Type>,
    default_tys: &mut Vec<&'a Type>,
    include_defaults: bool,
) -> syn::Result<()> {
    let is_named = matches!(fields, Fields::Named(_));
    for field in fields {
        let span = field
            .ident
            .as_ref()
            .map_or_else(Span::call_site, Ident::span);
        let attrs = parse_field_attrs(&field.attrs, span, is_named)?;
        let mut field_params = HashSet::new();
        collect_type_params(&field.ty, param_names, &mut field_params);
        if include_defaults
            && !field_params.is_empty()
            && (matches!(attrs.default, FieldDefault::Trait)
                || (attrs.skip && matches!(attrs.default, FieldDefault::None)))
        {
            default_tys.push(&field.ty);
        }
        if attrs.skip || attrs.with.is_some() {
            continue;
        }
        if attrs.flatten {
            if !field_params.is_empty() {
                flatten_tys.push(&field.ty);
            }
            continue;
        }
        used.extend(field_params);
    }
    Ok(())
}

fn collect_type_params(ty: &Type, param_names: &HashSet<String>, used: &mut HashSet<String>) {
    match ty {
        Type::Path(tp) => {
            if tp.qself.is_none()
                && tp.path.leading_colon.is_none()
                && let Some(first) = tp.path.segments.first()
                && param_names.contains(&first.ident.to_string())
            {
                used.insert(first.ident.to_string());
            }
            if let Some(qself) = &tp.qself {
                collect_type_params(&qself.ty, param_names, used);
            }
            for seg in &tp.path.segments {
                match &seg.arguments {
                    PathArguments::None => {}
                    PathArguments::AngleBracketed(ab) => {
                        for arg in &ab.args {
                            match arg {
                                GenericArgument::Type(inner) => {
                                    collect_type_params(inner, param_names, used);
                                }
                                GenericArgument::AssocType(assoc) => {
                                    collect_type_params(&assoc.ty, param_names, used);
                                }
                                _ => {}
                            }
                        }
                    }
                    PathArguments::Parenthesized(par) => {
                        for input in &par.inputs {
                            collect_type_params(input, param_names, used);
                        }
                        if let syn::ReturnType::Type(_, ret) = &par.output {
                            collect_type_params(ret, param_names, used);
                        }
                    }
                }
            }
        }
        Type::Reference(r) => collect_type_params(&r.elem, param_names, used),
        Type::Slice(s) => collect_type_params(&s.elem, param_names, used),
        Type::Array(a) => collect_type_params(&a.elem, param_names, used),
        Type::Tuple(t) => {
            for elem in &t.elems {
                collect_type_params(elem, param_names, used);
            }
        }
        Type::Paren(p) => collect_type_params(&p.elem, param_names, used),
        Type::Group(g) => collect_type_params(&g.elem, param_names, used),
        _ => {}
    }
}

fn validate_transparent_container(
    attrs: &ContainerAttrs,
    fields: &Fields,
    ident: &Ident,
) -> syn::Result<()> {
    let span = attrs.transparent_span.unwrap_or_else(|| ident.span());
    if attrs.constructor.is_some()
        || !attrs.module.is_empty()
        || attrs.deny_unknown_fields
        || attrs.rename_all.is_some()
    {
        return Err(syn::Error::new(
            span,
            "`#[fln(transparent)]` cannot be combined with `constructor`, `module`, `deny_unknown_fields`, or `rename_all`",
        ));
    }
    let is_named = matches!(fields, Fields::Named(_));
    let mut active_count = 0_usize;
    for field in fields {
        let f_span = field.ident.as_ref().map_or(span, Ident::span);
        let f_attrs = parse_field_attrs(&field.attrs, f_span, is_named)?;
        if !f_attrs.skip {
            if f_attrs.flatten
                || f_attrs.rename.is_some()
                || !f_attrs.aliases.is_empty()
                || !matches!(f_attrs.default, FieldDefault::None)
                || f_attrs.skip_if.is_some()
            {
                return Err(syn::Error::new(
                    f_span,
                    "`#[fln(transparent)]` active field cannot use `flatten`, `rename`, `alias`, `default`, or `skip_if`",
                ));
            }
            active_count += 1;
        }
    }
    if active_count != 1 {
        return Err(syn::Error::new(
            span,
            format!(
                "`#[fln(transparent)]` requires a struct with exactly 1 non-skipped field, found {active_count}"
            ),
        ));
    }
    Ok(())
}

fn strip_raw_ident(ident: &Ident) -> String {
    let raw = ident.to_string();
    raw.strip_prefix("r#").unwrap_or(&raw).to_owned()
}

fn expand_to_fln_struct(
    ident: &Ident,
    fields: &Fields,
    attrs: &ContainerAttrs,
    krate: &TokenStream,
) -> syn::Result<TokenStream> {
    if attrs.transparent {
        validate_transparent_container(attrs, fields, ident)?;
        return expand_to_fln_transparent(fields, krate);
    }

    let module = &attrs.module;
    match fields {
        Fields::Named(named) => {
            if attrs.constructor.is_none() && !module.is_empty() {
                return Err(syn::Error::new(
                    attrs.module_span.unwrap_or_else(|| ident.span()),
                    "`#[fln(module = \"...\")]` on a named struct requires `#[fln(constructor = \"...\")]`",
                ));
            }
            let rec = expand_to_fln_named_fields(named, attrs, None, krate)?;
            if let Some(con) = &attrs.constructor {
                let args = quote! { [#rec] };
                Ok(emit_to_fln_con(module, con, &args, krate))
            } else {
                Ok(rec)
            }
        }
        Fields::Unnamed(unnamed) => {
            let con = attrs
                .constructor
                .clone()
                .unwrap_or_else(|| strip_raw_ident(ident));
            validate_con_name(&con, ident.span())?;
            let elems = expand_to_fln_unnamed_fields(unnamed, None, krate)?;
            let args = quote! { [#(#elems),*] };
            Ok(emit_to_fln_con(module, &con, &args, krate))
        }
        Fields::Unit => {
            let con = attrs
                .constructor
                .clone()
                .unwrap_or_else(|| strip_raw_ident(ident));
            validate_con_name(&con, ident.span())?;
            let args = quote! { [] };
            Ok(emit_to_fln_con(module, &con, &args, krate))
        }
    }
}

fn expand_to_fln_transparent(fields: &Fields, krate: &TokenStream) -> syn::Result<TokenStream> {
    match fields {
        Fields::Named(named) => {
            for field in &named.named {
                let f_ident = field.ident.as_ref().expect("named field");
                let f_attrs = parse_field_attrs(&field.attrs, f_ident.span(), true)?;
                if !f_attrs.skip {
                    return Ok(emit_field_to_fln(
                        &quote! { &self.#f_ident },
                        &f_attrs,
                        krate,
                    ));
                }
            }
            unreachable!("validated single active field")
        }
        Fields::Unnamed(unnamed) => {
            for (idx, field) in unnamed.unnamed.iter().enumerate() {
                let f_attrs = parse_field_attrs(&field.attrs, Span::call_site(), false)?;
                if !f_attrs.skip {
                    let index = Index::from(idx);
                    return Ok(emit_field_to_fln(&quote! { &self.#index }, &f_attrs, krate));
                }
            }
            unreachable!("validated single active field")
        }
        Fields::Unit => unreachable!("validated single active field"),
    }
}

fn expand_to_fln_unnamed_fields(
    unnamed: &FieldsUnnamed,
    bindings: Option<&[Option<Ident>]>,
    krate: &TokenStream,
) -> syn::Result<Vec<TokenStream>> {
    let mut elems = Vec::with_capacity(unnamed.unnamed.len());
    for (idx, field) in unnamed.unnamed.iter().enumerate() {
        let f_attrs = parse_field_attrs(&field.attrs, Span::call_site(), false)?;
        if f_attrs.skip {
            continue;
        }
        let val_expr = if let Some(idents) = bindings {
            let b = idents[idx].as_ref().expect("active tuple field binding");
            quote! { #b }
        } else {
            let index = Index::from(idx);
            quote! { &self.#index }
        };
        elems.push(emit_field_to_fln(&val_expr, &f_attrs, krate));
    }
    Ok(elems)
}

fn expand_to_fln_enum(
    variants: &Punctuated<Variant, Token![,]>,
    attrs: &ContainerAttrs,
    krate: &TokenStream,
) -> syn::Result<TokenStream> {
    validate_enum_variants(variants)?;
    let module = &attrs.module;
    let mut arms = Vec::with_capacity(variants.len());
    for variant in variants {
        let v_ident = &variant.ident;
        let v_attrs = parse_variant_attrs(&variant.attrs)?;
        let con_name = v_attrs
            .rename
            .map_or_else(|| strip_raw_ident(v_ident), |(n, _)| n);
        let arm = match &variant.fields {
            Fields::Unit => {
                let args = quote! { [] };
                let expr = emit_to_fln_con(module, &con_name, &args, krate);
                quote! { Self::#v_ident => #expr, }
            }
            Fields::Unnamed(unnamed) => {
                let mut pats = Vec::with_capacity(unnamed.unnamed.len());
                let mut bindings: Vec<Option<Ident>> = Vec::with_capacity(unnamed.unnamed.len());
                for (i, field) in unnamed.unnamed.iter().enumerate() {
                    let f_attrs = parse_field_attrs(&field.attrs, Span::call_site(), false)?;
                    if f_attrs.skip {
                        pats.push(quote! { _ });
                        bindings.push(None);
                    } else {
                        let ident = format_ident!("__f{i}");
                        pats.push(quote! { #ident });
                        bindings.push(Some(ident));
                    }
                }
                let elems = expand_to_fln_unnamed_fields(unnamed, Some(&bindings), krate)?;
                let args = quote! { [#(#elems),*] };
                let expr = emit_to_fln_con(module, &con_name, &args, krate);
                quote! { Self::#v_ident(#(#pats),*) => #expr, }
            }
            Fields::Named(named) => {
                let mut pats = Vec::with_capacity(named.named.len());
                let mut bindings: Vec<Option<Ident>> = Vec::with_capacity(named.named.len());
                for (i, field) in named.named.iter().enumerate() {
                    let f_ident = field.ident.as_ref().expect("named field");
                    let f_attrs = parse_field_attrs(&field.attrs, f_ident.span(), true)?;
                    if f_attrs.skip {
                        pats.push(quote! { #f_ident: _ });
                        bindings.push(None);
                    } else {
                        let fv = format_ident!("__fv_{i}");
                        pats.push(quote! { #f_ident: #fv });
                        bindings.push(Some(fv));
                    }
                }
                let rec = expand_to_fln_named_fields(named, attrs, Some(&bindings), krate)?;
                let args = quote! { [#rec] };
                let expr = emit_to_fln_con(module, &con_name, &args, krate);
                quote! { Self::#v_ident { #(#pats),* } => #expr, }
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
    bindings: Option<&[Option<Ident>]>,
    krate: &TokenStream,
) -> syn::Result<TokenStream> {
    let stmts = expand_to_fln_named_stmts(named, container, bindings, &quote! { __fields }, krate)?;
    if stmts.is_empty() {
        return Ok(quote! { #krate::Value::Record(::std::collections::BTreeMap::new()) });
    }
    Ok(quote! {
        {
            let mut __fields_map = ::std::collections::BTreeMap::new();
            let __fields = &mut __fields_map;
            #(#stmts)*
            #krate::Value::Record(__fields_map)
        }
    })
}

fn expand_to_fln_named_stmts(
    named: &FieldsNamed,
    container: &ContainerAttrs,
    bindings: Option<&[Option<Ident>]>,
    target_map: &TokenStream,
    krate: &TokenStream,
) -> syn::Result<Vec<TokenStream>> {
    let mut seen_names = HashSet::new();
    let mut stmts = Vec::with_capacity(named.named.len());
    for (idx, field) in named.named.iter().enumerate() {
        let f_ident = field.ident.as_ref().expect("named field");
        let f_attrs = parse_field_attrs(&field.attrs, f_ident.span(), true)?;
        if f_attrs.skip {
            continue;
        }
        let val_expr = if let Some(idents) = bindings {
            let b = idents[idx].as_ref().expect("active named field binding");
            quote! { #b }
        } else {
            quote! { &self.#f_ident }
        };
        if f_attrs.flatten {
            let merge = quote! {
                #krate::FlattenToFln::flatten_into_record(#val_expr, #target_map);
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
        register_unique_field_names(&fln_name, f_ident.span(), &f_attrs.aliases, &mut seen_names)?;
        let encoded = emit_field_to_fln(&val_expr, &f_attrs, krate);
        if let Some(skip_fn) = f_attrs.skip_if {
            stmts.push(quote! {
                if !#skip_fn(#val_expr) {
                    #target_map.insert(
                        ::std::string::String::from(#fln_name),
                        #encoded,
                    );
                }
            });
        } else {
            stmts.push(quote! {
                #target_map.insert(
                    ::std::string::String::from(#fln_name),
                    #encoded,
                );
            });
        }
    }
    Ok(stmts)
}

fn emit_field_to_fln(
    val_expr: &TokenStream,
    attrs: &FieldAttrs,
    krate: &TokenStream,
) -> TokenStream {
    if let Some(with_mod) = &attrs.with {
        quote! { #with_mod::to_fln(#val_expr) }
    } else {
        quote! { #krate::ToFln::to_fln(#val_expr) }
    }
}

fn emit_to_fln_con(
    module: &[String],
    con: &str,
    args: &TokenStream,
    krate: &TokenStream,
) -> TokenStream {
    if module.is_empty() {
        quote! { #krate::Value::constructor(#con, #args) }
    } else {
        quote! { #krate::Value::qualified_constructor([#(#module),*], #con, #args) }
    }
}

fn expand_from_fln_struct(
    ident: &Ident,
    fields: &Fields,
    attrs: &ContainerAttrs,
    mode: DecodeMode,
    collect_all: bool,
    krate: &TokenStream,
) -> syn::Result<TokenStream> {
    if attrs.transparent {
        validate_transparent_container(attrs, fields, ident)?;
        return expand_from_fln_transparent(fields, mode, collect_all, krate);
    }

    let module = &attrs.module;
    let self_ctor = quote! { Self };
    match fields {
        Fields::Named(named) => {
            if attrs.constructor.is_none() && !module.is_empty() {
                return Err(syn::Error::new(
                    attrs.module_span.unwrap_or_else(|| ident.span()),
                    "`#[fln(module = \"...\")]` on a named struct requires `#[fln(constructor = \"...\")]`",
                ));
            }
            if let Some(con) = &attrs.constructor {
                let target = quote! { __body };
                let inner_rec = expand_from_fln_named_fields(
                    &self_ctor,
                    named,
                    attrs,
                    mode,
                    collect_all,
                    &target,
                    krate,
                )?;
                let arity_err = emit_decode_err(
                    &quote! { ::std::format!("`{}` expects exactly 1 record argument", #con) },
                    mode,
                    collect_all,
                    krate,
                );
                let body = quote! {
                    match __args {
                        [__body] => #inner_rec,
                        _ => #arity_err,
                    }
                };
                Ok(emit_match_con(module, con, mode, collect_all, &body, krate))
            } else {
                let target = quote! { value };
                expand_from_fln_named_fields(
                    &self_ctor,
                    named,
                    attrs,
                    mode,
                    collect_all,
                    &target,
                    krate,
                )
            }
        }
        Fields::Unnamed(unnamed) => {
            let con = attrs
                .constructor
                .clone()
                .unwrap_or_else(|| strip_raw_ident(ident));
            validate_con_name(&con, ident.span())?;
            let parse_args =
                expand_from_fln_tuple_args(&self_ctor, unnamed, &con, mode, collect_all, krate)?;
            Ok(emit_match_con(
                module,
                &con,
                mode,
                collect_all,
                &parse_args,
                krate,
            ))
        }
        Fields::Unit => {
            let con = attrs
                .constructor
                .clone()
                .unwrap_or_else(|| strip_raw_ident(ident));
            validate_con_name(&con, ident.span())?;
            let arity_err = emit_decode_err(
                &quote! { ::std::format!("`{}` takes no arguments", #con) },
                mode,
                collect_all,
                krate,
            );
            let body = quote! {
                if __args.is_empty() {
                    ::core::result::Result::Ok(Self)
                } else {
                    #arity_err
                }
            };
            Ok(emit_match_con(
                module,
                &con,
                mode,
                collect_all,
                &body,
                krate,
            ))
        }
    }
}

fn expand_from_fln_transparent(
    fields: &Fields,
    mode: DecodeMode,
    collect_all: bool,
    krate: &TokenStream,
) -> syn::Result<TokenStream> {
    match fields {
        Fields::Named(named) => {
            let mut assigns = Vec::with_capacity(named.named.len());
            for field in &named.named {
                let f_ident = field.ident.as_ref().expect("named field");
                let f_attrs = parse_field_attrs(&field.attrs, f_ident.span(), true)?;
                if f_attrs.skip {
                    let default_expr = f_attrs.default.expr();
                    assigns.push(quote! { #f_ident: #default_expr });
                } else {
                    let decoded =
                        emit_value_decode(&quote! { value }, &f_attrs, mode, collect_all, krate);
                    assigns.push(quote! { #f_ident: #decoded? });
                }
            }
            Ok(quote! {
                ::core::result::Result::Ok(Self { #(#assigns,)* })
            })
        }
        Fields::Unnamed(unnamed) => {
            let mut elems = Vec::with_capacity(unnamed.unnamed.len());
            for field in &unnamed.unnamed {
                let f_attrs = parse_field_attrs(&field.attrs, Span::call_site(), false)?;
                if f_attrs.skip {
                    let default_expr = f_attrs.default.expr();
                    elems.push(default_expr);
                } else {
                    let decoded =
                        emit_value_decode(&quote! { value }, &f_attrs, mode, collect_all, krate);
                    elems.push(quote! { #decoded? });
                }
            }
            Ok(quote! {
                ::core::result::Result::Ok(Self(#(#elems),*))
            })
        }
        Fields::Unit => unreachable!("validated single active field"),
    }
}

fn expand_from_fln_enum(
    variants: &Punctuated<Variant, Token![,]>,
    attrs: &ContainerAttrs,
    mode: DecodeMode,
    collect_all: bool,
    krate: &TokenStream,
) -> syn::Result<TokenStream> {
    if variants.is_empty() {
        return Ok(emit_decode_err(
            &quote! { "cannot decode uninhabited enum" },
            mode,
            collect_all,
            krate,
        ));
    }
    validate_enum_variants(variants)?;
    let module = &attrs.module;
    let mut arms = Vec::with_capacity(variants.len());
    let mut expected_names = Vec::with_capacity(variants.len());

    for variant in variants {
        let (arm, full_name) = expand_enum_variant_arm(variant, attrs, mode, collect_all, krate)?;
        arms.push(arm);
        expected_names.push(full_name);
    }

    let expected_list = expected_names.join(", ");
    let unexpected_con_err = emit_decode_err(
        &quote! {
            ::std::format!(
                "unexpected constructor `{}`; expected one of: {}",
                __con.full_name(),
                #expected_list
            )
        },
        mode,
        collect_all,
        krate,
    );
    let expected_label = format!("constructor ({expected_list})");
    let unexpected_kind_err = emit_unexpected_err(&expected_label, mode, collect_all, krate);

    Ok(emit_enum_dispatch(
        module,
        &arms,
        &unexpected_con_err,
        &unexpected_kind_err,
        mode,
        krate,
    ))
}

fn expand_enum_variant_arm(
    variant: &Variant,
    attrs: &ContainerAttrs,
    mode: DecodeMode,
    collect_all: bool,
    krate: &TokenStream,
) -> syn::Result<(TokenStream, String)> {
    let v_ident = &variant.ident;
    let v_attrs = parse_variant_attrs(&variant.attrs)?;
    let con_name = v_attrs
        .rename
        .map_or_else(|| strip_raw_ident(v_ident), |(n, _)| n);
    let full_expected = format_full_con(&attrs.module, &con_name);

    let mut match_names = vec![con_name.clone()];
    match_names.extend(v_attrs.aliases.iter().map(|(a, _)| a.clone()));

    let variant_ctor = quote! { Self::#v_ident };
    let arm_body = match &variant.fields {
        Fields::Unit => {
            let arity_err = emit_decode_err(
                &quote! { ::std::format!("`{}` takes no arguments", #con_name) },
                mode,
                collect_all,
                krate,
            );
            quote! {
                if __args.is_empty() {
                    ::core::result::Result::Ok(Self::#v_ident)
                } else {
                    #arity_err
                }
            }
        }
        Fields::Unnamed(unnamed) => {
            expand_from_fln_tuple_args(&variant_ctor, unnamed, &con_name, mode, collect_all, krate)?
        }
        Fields::Named(named) => {
            let target = quote! { __body };
            let inner_rec = expand_from_fln_named_fields(
                &variant_ctor,
                named,
                attrs,
                mode,
                collect_all,
                &target,
                krate,
            )?;
            let arity_err = emit_decode_err(
                &quote! { ::std::format!("`{}` expects exactly 1 record argument", #con_name) },
                mode,
                collect_all,
                krate,
            );
            quote! {
                match __args {
                    [__body] => #inner_rec,
                    _ => #arity_err,
                }
            }
        }
    };
    Ok((quote! { #(#match_names)|* => { #arm_body } }, full_expected))
}

fn emit_enum_dispatch(
    module: &[String],
    arms: &[TokenStream],
    unexpected_con_err: &TokenStream,
    unexpected_kind_err: &TokenStream,
    mode: DecodeMode,
    krate: &TokenStream,
) -> TokenStream {
    let path_check = emit_module_path_check(module, mode);
    if mode.is_spanned() {
        quote! {
            match &value.kind {
                #krate::SpannedValueKind::Constructor(__con) if #path_check => {
                    let __args = __con.args.as_slice();
                    match __con.name.get_ref().as_str() {
                        #(#arms)*
                        _ => #unexpected_con_err,
                    }
                }
                #krate::SpannedValueKind::Constructor(__con) => #unexpected_con_err,
                _ => #unexpected_kind_err,
            }
        }
    } else {
        quote! {
            match value {
                #krate::Value::Constructor(__con) if #path_check => {
                    let __args = __con.args.as_slice();
                    match __con.name.as_str() {
                        #(#arms)*
                        _ => #unexpected_con_err,
                    }
                }
                #krate::Value::Constructor(__con) => #unexpected_con_err,
                _ => #unexpected_kind_err,
            }
        }
    }
}

fn emit_module_path_check(module: &[String], mode: DecodeMode) -> TokenStream {
    if module.is_empty() {
        return quote! { __con.path.is_empty() };
    }
    let expected_len = module.len();
    if mode.is_spanned() {
        quote! {
            __con.path.len() == #expected_len
                && __con
                    .path
                    .iter()
                    .zip([#(#module),*])
                    .all(|(__seg, __exp)| __seg.get_ref() == __exp)
        }
    } else {
        quote! {
            __con.path.len() == #expected_len
                && __con
                    .path
                    .iter()
                    .zip([#(#module),*])
                    .all(|(__seg, __exp)| __seg == __exp)
        }
    }
}

fn expand_from_fln_tuple_args(
    ctor: &TokenStream,
    unnamed: &FieldsUnnamed,
    con_name: &str,
    mode: DecodeMode,
    collect_all: bool,
    krate: &TokenStream,
) -> syn::Result<TokenStream> {
    let mut parsed_fields: Vec<(usize, FieldAttrs)> = Vec::with_capacity(unnamed.unnamed.len());
    for (idx, field) in unnamed.unnamed.iter().enumerate() {
        let f_attrs = parse_field_attrs(&field.attrs, Span::call_site(), false)?;
        parsed_fields.push((idx, f_attrs));
    }

    let active_indices: Vec<usize> = parsed_fields
        .iter()
        .filter(|(_, a)| !a.skip)
        .map(|(i, _)| *i)
        .collect();
    let active_count = active_indices.len();
    let arg_bindings: Vec<Ident> = (0..active_count).map(|i| format_ident!("__a{i}")).collect();

    let arity_err = emit_decode_err(
        &quote! { ::std::format!("`{}` expects exactly {} arguments", #con_name, #active_count) },
        mode,
        collect_all,
        krate,
    );

    if !collect_all {
        let mut arg_pos = 0_usize;
        let mut ctor_exprs = Vec::with_capacity(parsed_fields.len());
        for (_, f_attrs) in &parsed_fields {
            if f_attrs.skip {
                ctor_exprs.push(f_attrs.default.expr());
            } else {
                let b = &arg_bindings[arg_pos];
                let decoded = emit_value_decode(&quote! { #b }, f_attrs, mode, false, krate);
                ctor_exprs.push(quote! { #decoded.map_err(|__e| __e.in_arg(#arg_pos))? });
                arg_pos += 1;
            }
        }
        return Ok(quote! {
            match __args {
                [#(#arg_bindings),*] => ::core::result::Result::Ok(#ctor(#(#ctor_exprs),*)),
                _ => #arity_err,
            }
        });
    }

    let mut arg_pos = 0_usize;
    let mut decode_stmts = Vec::with_capacity(parsed_fields.len());
    let mut unwrap_stmts = Vec::with_capacity(active_count);
    let mut ctor_exprs = Vec::with_capacity(parsed_fields.len());
    for (idx, f_attrs) in &parsed_fields {
        let field_var = format_ident!("__tf_{idx}");
        if f_attrs.skip {
            let default_expr = f_attrs.default.expr();
            decode_stmts.push(quote! { let #field_var = #default_expr; });
        } else {
            let b = &arg_bindings[arg_pos];
            let decoded = emit_value_decode(&quote! { #b }, f_attrs, mode, true, krate);
            decode_stmts.push(quote! {
                let #field_var = match #decoded {
                    ::core::result::Result::Ok(__v) => ::core::option::Option::Some(__v),
                    ::core::result::Result::Err(__es) => {
                        __errors.extend(__es.in_arg(#arg_pos));
                        ::core::option::Option::None
                    }
                };
            });
            unwrap_stmts.push(quote! {
                let ::core::option::Option::Some(#field_var) = #field_var else {
                    return ::core::result::Result::Err(#krate::DecodeErrors::new(__errors));
                };
            });
            arg_pos += 1;
        }
        ctor_exprs.push(quote! { #field_var });
    }

    Ok(quote! {
        match __args {
            [#(#arg_bindings),*] => {
                let mut __errors: ::std::vec::Vec<#krate::DecodeError> = ::std::vec::Vec::new();
                #(#decode_stmts)*
                if !__errors.is_empty() {
                    return ::core::result::Result::Err(#krate::DecodeErrors::new(__errors));
                }
                #(#unwrap_stmts)*
                ::core::result::Result::Ok(#ctor(#(#ctor_exprs),*))
            }
            _ => #arity_err,
        }
    })
}

struct NamedRecordCodegen<'a> {
    direct_stmts: Vec<TokenStream>,
    flatten_stmts: Vec<TokenStream>,
    unwrap_stmts: Vec<TokenStream>,
    field_assigns: Vec<TokenStream>,
    all_direct_keys: Vec<String>,
    flatten_types: Vec<&'a Type>,
}

fn build_named_record_codegen<'a>(
    named: &'a FieldsNamed,
    container: &ContainerAttrs,
    mode: DecodeMode,
    collect_all: bool,
    krate: &TokenStream,
) -> syn::Result<NamedRecordCodegen<'a>> {
    let mut seen_names = HashSet::new();
    let mut direct_stmts = Vec::new();
    let mut flatten_stmts = Vec::new();
    let mut unwrap_stmts = Vec::new();
    let mut field_assigns = Vec::with_capacity(named.named.len());
    let mut all_direct_keys = Vec::new();
    let mut flatten_types = Vec::new();

    for (idx, field) in named.named.iter().enumerate() {
        let f_ident = field.ident.as_ref().expect("named field");
        let f_attrs = parse_field_attrs(&field.attrs, f_ident.span(), true)?;
        let binding = format_ident!("__field_{idx}");

        if f_attrs.skip {
            let default_expr = f_attrs.default.expr();
            direct_stmts.push(quote! { let #binding = #default_expr; });
            field_assigns.push(quote! { #f_ident: #binding });
            continue;
        }

        if f_attrs.flatten {
            flatten_types.push(&field.ty);
            push_flatten_decode_stmt(
                &binding,
                &field.ty,
                mode,
                collect_all,
                krate,
                &mut flatten_stmts,
                &mut unwrap_stmts,
            );
            field_assigns.push(quote! { #f_ident: #binding });
            continue;
        }

        let fln_name = resolve_field_name(f_ident, &f_attrs, container.rename_all)?;
        register_unique_field_names(&fln_name, f_ident.span(), &f_attrs.aliases, &mut seen_names)?;
        all_direct_keys.push(fln_name.clone());
        let alias_strs: Vec<&str> = f_attrs.aliases.iter().map(|(a, _)| a.as_str()).collect();
        for &alias in &alias_strs {
            all_direct_keys.push(alias.to_owned());
        }

        if collect_all {
            let decode_stmt = emit_record_field_collect_all(
                &binding,
                &fln_name,
                &alias_strs,
                &f_attrs,
                mode,
                krate,
            );
            direct_stmts.push(decode_stmt);
            unwrap_stmts.push(quote! {
                let ::core::option::Option::Some(#binding) = #binding else {
                    return ::core::result::Result::Err(#krate::DecodeErrors::new(__errors));
                };
            });
        } else {
            let decode_expr = emit_record_field_fail_fast(&fln_name, &alias_strs, &f_attrs, mode);
            direct_stmts.push(quote! { let #binding = #decode_expr; });
        }
        field_assigns.push(quote! { #f_ident: #binding });
    }

    Ok(NamedRecordCodegen {
        direct_stmts,
        flatten_stmts,
        unwrap_stmts,
        field_assigns,
        all_direct_keys,
        flatten_types,
    })
}

fn emit_deny_unknown_expr(
    container_deny: bool,
    flatten_types: &[&Type],
    mode: DecodeMode,
    krate: &TokenStream,
) -> TokenStream {
    if container_deny {
        return quote! { true };
    }
    if flatten_types.is_empty() {
        return quote! { false };
    }
    let flatten_trait = mode.flatten_trait_path(krate);
    let checks = flatten_types
        .iter()
        .map(|ty| quote! { <#ty as #flatten_trait>::DENY_UNKNOWN_FIELDS });
    quote! { #(#checks)||* }
}

#[expect(
    clippy::too_many_arguments,
    reason = "emits FlattenFromFln / FlattenFromSpannedFln impl block from split generics"
)]
fn emit_flatten_from_impl(
    name: &Ident,
    impl_generics: &syn::ImplGenerics<'_>,
    ty_generics: &syn::TypeGenerics<'_>,
    where_clause: Option<&syn::WhereClause>,
    named: &FieldsNamed,
    attrs: &ContainerAttrs,
    mode: DecodeMode,
    krate: &TokenStream,
) -> syn::Result<TokenStream> {
    let ff = build_named_record_codegen(named, attrs, mode, false, krate)?;
    let all = build_named_record_codegen(named, attrs, mode, true, krate)?;
    let deny_const =
        emit_deny_unknown_expr(attrs.deny_unknown_fields, &ff.flatten_types, mode, krate);
    let flatten_trait = mode.flatten_trait_path(krate);

    let direct_keys = &ff.all_direct_keys;
    let has_direct = if direct_keys.is_empty() {
        quote! { false }
    } else {
        quote! { __dec.has_unread_any(&[#(#direct_keys),*]) }
    };
    let has_nested: Vec<TokenStream> = ff
        .flatten_types
        .iter()
        .map(|ty| quote! { <#ty as #flatten_trait>::has_any_field(__dec) })
        .collect();
    let has_any_body = if has_nested.is_empty() {
        has_direct
    } else {
        quote! { #has_direct || #(#has_nested)||* }
    };

    let ff_direct = &ff.direct_stmts;
    let ff_flatten = &ff.flatten_stmts;
    let ff_assigns = &ff.field_assigns;

    let all_direct = &all.direct_stmts;
    let all_flatten = &all.flatten_stmts;
    let all_unwraps = &all.unwrap_stmts;
    let all_assigns = &all.field_assigns;

    let (dec_ty, parse_fn, parse_all_fn) = if mode.is_spanned() {
        (
            quote! { #krate::SpannedRecordDecoder<'_> },
            format_ident!("parse_flattened_spanned"),
            format_ident!("parse_flattened_spanned_all"),
        )
    } else {
        (
            quote! { #krate::RecordDecoder<'_> },
            format_ident!("parse_flattened"),
            format_ident!("parse_flattened_all"),
        )
    };

    Ok(quote! {
        #[automatically_derived]
        impl #impl_generics #flatten_trait for #name #ty_generics #where_clause {
            const DENY_UNKNOWN_FIELDS: bool = #deny_const;

            #[allow(unused_variables)]
            fn has_any_field(__dec: &#dec_ty) -> bool {
                #has_any_body
            }

            #[allow(unused_mut, unused_variables)]
            fn #parse_fn(__dec: &mut #dec_ty) -> #krate::DecodeResult<Self> {
                #(#ff_direct)*
                #(#ff_flatten)*
                ::core::result::Result::Ok(Self {
                    #(#ff_assigns,)*
                })
            }

            #[allow(unused_mut, unused_variables)]
            fn #parse_all_fn(
                __dec: &mut #dec_ty,
            ) -> ::core::result::Result<Self, #krate::DecodeErrors> {
                let mut __errors: ::std::vec::Vec<#krate::DecodeError> = ::std::vec::Vec::new();
                #(#all_direct)*
                #(#all_flatten)*
                if !__errors.is_empty() {
                    return ::core::result::Result::Err(#krate::DecodeErrors::new(__errors));
                }
                #(#all_unwraps)*
                ::core::result::Result::Ok(Self {
                    #(#all_assigns,)*
                })
            }
        }
    })
}

fn expand_from_fln_named_fields(
    ctor: &TokenStream,
    named: &FieldsNamed,
    container: &ContainerAttrs,
    mode: DecodeMode,
    collect_all: bool,
    target_ident: &TokenStream,
    krate: &TokenStream,
) -> syn::Result<TokenStream> {
    let codegen = build_named_record_codegen(named, container, mode, collect_all, krate)?;
    let deny_expr = emit_deny_unknown_expr(
        container.deny_unknown_fields,
        &codegen.flatten_types,
        mode,
        krate,
    );

    Ok(emit_record_block(
        ctor,
        &deny_expr,
        mode,
        collect_all,
        target_ident,
        krate,
        &codegen.direct_stmts,
        &codegen.flatten_stmts,
        &codegen.unwrap_stmts,
        &codegen.field_assigns,
    ))
}

fn push_flatten_decode_stmt(
    binding: &Ident,
    field_ty: &Type,
    mode: DecodeMode,
    collect_all: bool,
    krate: &TokenStream,
    flatten_stmts: &mut Vec<TokenStream>,
    unwrap_stmts: &mut Vec<TokenStream>,
) {
    if collect_all {
        let parse_all = mode.flatten_parse_all_fn(krate, field_ty);
        flatten_stmts.push(quote! {
            let #binding = match #parse_all(__dec) {
                ::core::result::Result::Ok(__v) => ::core::option::Option::Some(__v),
                ::core::result::Result::Err(__es) => {
                    __errors.extend(__es);
                    ::core::option::Option::None
                }
            };
        });
        unwrap_stmts.push(quote! {
            let ::core::option::Option::Some(#binding) = #binding else {
                return ::core::result::Result::Err(#krate::DecodeErrors::new(__errors));
            };
        });
    } else {
        let parse_fn = mode.flatten_parse_fn(krate, field_ty);
        flatten_stmts.push(quote! { let #binding = #parse_fn(__dec)?; });
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal codegen emitter assembling pre-built statement slices"
)]
fn emit_record_block(
    ctor: &TokenStream,
    deny_unknown_expr: &TokenStream,
    mode: DecodeMode,
    collect_all: bool,
    target_ident: &TokenStream,
    krate: &TokenStream,
    direct_stmts: &[TokenStream],
    flatten_stmts: &[TokenStream],
    unwrap_stmts: &[TokenStream],
    field_assigns: &[TokenStream],
) -> TokenStream {
    if !collect_all {
        let finish = quote! {
            if #deny_unknown_expr {
                __dec_storage.finish()?;
            }
        };
        return if mode.is_spanned() {
            quote! {
                #krate::with_spanned_record(#target_ident, |__fields, __span| {
                    let mut __dec_storage = #krate::SpannedRecordDecoder::new(__fields, __span);
                    let __dec = &mut __dec_storage;
                    #(#direct_stmts)*
                    #(#flatten_stmts)*
                    #finish
                    ::core::result::Result::Ok(#ctor {
                        #(#field_assigns,)*
                    })
                })
            }
        } else {
            quote! {
                #krate::with_record(#target_ident, |__rec| {
                    let mut __dec_storage = #krate::RecordDecoder::new(__rec);
                    let __dec = &mut __dec_storage;
                    #(#direct_stmts)*
                    #(#flatten_stmts)*
                    #finish
                    ::core::result::Result::Ok(#ctor {
                        #(#field_assigns,)*
                    })
                })
            }
        };
    }

    let finish_all = quote! {
        if #deny_unknown_expr {
            __errors.extend(__dec.unknown_field_errors());
        }
    };
    if mode.is_spanned() {
        quote! {
            match &#target_ident.kind {
                #krate::SpannedValueKind::Record(__fields) => {
                    let mut __dec_storage = #krate::SpannedRecordDecoder::new(__fields, #target_ident.span);
                    let __dec = &mut __dec_storage;
                    let mut __errors: ::std::vec::Vec<#krate::DecodeError> = ::std::vec::Vec::new();
                    #(#direct_stmts)*
                    #(#flatten_stmts)*
                    #finish_all
                    if !__errors.is_empty() {
                        return ::core::result::Result::Err(#krate::DecodeErrors::new(__errors));
                    }
                    #(#unwrap_stmts)*
                    ::core::result::Result::Ok(#ctor {
                        #(#field_assigns,)*
                    })
                }
                _ => ::core::result::Result::Err(#krate::DecodeErrors::from(
                    #krate::DecodeError::unexpected_spanned(#target_ident, "record"),
                )),
            }
        }
    } else {
        quote! {
            match #target_ident {
                #krate::Value::Record(__rec) => {
                    let mut __dec_storage = #krate::RecordDecoder::new(__rec);
                    let __dec = &mut __dec_storage;
                    let mut __errors: ::std::vec::Vec<#krate::DecodeError> = ::std::vec::Vec::new();
                    #(#direct_stmts)*
                    #(#flatten_stmts)*
                    #finish_all
                    if !__errors.is_empty() {
                        return ::core::result::Result::Err(#krate::DecodeErrors::new(__errors));
                    }
                    #(#unwrap_stmts)*
                    ::core::result::Result::Ok(#ctor {
                        #(#field_assigns,)*
                    })
                }
                __other => ::core::result::Result::Err(#krate::DecodeErrors::from(
                    #krate::DecodeError::unexpected(__other, "record"),
                )),
            }
        }
    }
}

fn emit_record_field_fail_fast(
    fln_name: &str,
    aliases: &[&str],
    attrs: &FieldAttrs,
    mode: DecodeMode,
) -> TokenStream {
    if let Some(with_mod) = &attrs.with {
        let with_fn = mode.with_parse_fn(with_mod);
        return match &attrs.default {
            FieldDefault::None => quote! {
                __dec.field_aliases_with(#fln_name, &[#(#aliases),*], |__v| #with_fn(__v))?
            },
            FieldDefault::Trait | FieldDefault::Func(_) => {
                let default_expr = attrs.default.expr();
                quote! {
                    match __dec.field_opt_aliases_with(#fln_name, &[#(#aliases),*], |__v| #with_fn(__v))? {
                        ::core::option::Option::Some(__v) => __v,
                        ::core::option::Option::None => #default_expr,
                    }
                }
            }
        };
    }

    match &attrs.default {
        FieldDefault::None => quote! { __dec.field_aliases(#fln_name, &[#(#aliases),*])? },
        FieldDefault::Trait => {
            quote! { __dec.field_or_default_aliases(#fln_name, &[#(#aliases),*])? }
        }
        FieldDefault::Func(func) => {
            quote! { __dec.field_or_else_aliases(#fln_name, &[#(#aliases),*], #func)? }
        }
    }
}

fn emit_record_field_collect_all(
    binding: &Ident,
    fln_name: &str,
    aliases: &[&str],
    attrs: &FieldAttrs,
    mode: DecodeMode,
    krate: &TokenStream,
) -> TokenStream {
    let call = if let Some(with_mod) = &attrs.with {
        let with_fn = mode.with_parse_fn(with_mod);
        match &attrs.default {
            FieldDefault::None => quote! {
                __dec.field_aliases_with_all(#fln_name, &[#(#aliases),*], |__v| {
                    #with_fn(__v).map_err(#krate::DecodeErrors::from)
                })
            },
            FieldDefault::Trait | FieldDefault::Func(_) => quote! {
                __dec.field_opt_aliases_with_all(#fln_name, &[#(#aliases),*], |__v| {
                    #with_fn(__v).map_err(#krate::DecodeErrors::from)
                })
            },
        }
    } else {
        match &attrs.default {
            FieldDefault::None => quote! { __dec.field_aliases_all(#fln_name, &[#(#aliases),*]) },
            FieldDefault::Trait | FieldDefault::Func(_) => {
                quote! { __dec.field_opt_aliases_all(#fln_name, &[#(#aliases),*]) }
            }
        }
    };

    match &attrs.default {
        FieldDefault::None => quote! {
            let #binding = match #call {
                ::core::result::Result::Ok(__v) => ::core::option::Option::Some(__v),
                ::core::result::Result::Err(__es) => {
                    __errors.extend(__es);
                    ::core::option::Option::None
                }
            };
        },
        FieldDefault::Trait | FieldDefault::Func(_) => {
            let default_expr = attrs.default.expr();
            quote! {
                let #binding = match #call {
                    ::core::result::Result::Ok(::core::option::Option::Some(__v)) => {
                        ::core::option::Option::Some(__v)
                    }
                    ::core::result::Result::Ok(::core::option::Option::None) => {
                        ::core::option::Option::Some(#default_expr)
                    }
                    ::core::result::Result::Err(__es) => {
                        __errors.extend(__es);
                        ::core::option::Option::None
                    }
                };
            }
        }
    }
}

fn emit_value_decode(
    val_expr: &TokenStream,
    attrs: &FieldAttrs,
    mode: DecodeMode,
    collect_all: bool,
    krate: &TokenStream,
) -> TokenStream {
    if let Some(with_mod) = &attrs.with {
        let with_fn = mode.with_parse_fn(with_mod);
        if collect_all {
            quote! { #with_fn(#val_expr).map_err(#krate::DecodeErrors::from) }
        } else {
            quote! { #with_fn(#val_expr) }
        }
    } else if collect_all {
        let parse_all = mode.parse_all_fn(krate);
        quote! { #parse_all(#val_expr) }
    } else {
        let parse_fn = mode.parse_fn(krate);
        quote! { #parse_fn(#val_expr) }
    }
}

fn emit_match_con(
    module: &[String],
    con: &str,
    mode: DecodeMode,
    collect_all: bool,
    body: &TokenStream,
    krate: &TokenStream,
) -> TokenStream {
    if !collect_all {
        return if mode.is_spanned() {
            quote! {
                #krate::with_spanned_qualified_constructor(&[#(#module),*], #con, value, |__args| {
                    #body
                })
            }
        } else {
            quote! {
                #krate::with_qualified_constructor(&[#(#module),*], #con, value, |__args| {
                    #body
                })
            }
        };
    }

    let expected_name = format_full_con(module, con);
    let wrong_con_err = emit_decode_err(
        &quote! {
            ::std::format!(
                "unexpected constructor `{}`; expected `{}`",
                __con.full_name(),
                #expected_name
            )
        },
        mode,
        true,
        krate,
    );
    let expected_label = format!("constructor `{expected_name}`");
    let wrong_kind_err = emit_unexpected_err(&expected_label, mode, true, krate);

    if mode.is_spanned() {
        let expected_len = module.len();
        quote! {
            match &value.kind {
                #krate::SpannedValueKind::Constructor(__con)
                    if __con.name.get_ref() == #con
                        && __con.path.len() == #expected_len
                        && __con
                            .path
                            .iter()
                            .zip([#(#module),*])
                            .all(|(__seg, __exp)| __seg.get_ref() == __exp) =>
                {
                    let __args = __con.args.as_slice();
                    #body
                }
                #krate::SpannedValueKind::Constructor(__con) => #wrong_con_err,
                _ => #wrong_kind_err,
            }
        }
    } else {
        let expected_len = module.len();
        quote! {
            match value {
                #krate::Value::Constructor(__con)
                    if __con.name == #con
                        && __con.path.len() == #expected_len
                        && __con
                            .path
                            .iter()
                            .zip([#(#module),*])
                            .all(|(__seg, __exp)| __seg == __exp) =>
                {
                    let __args = __con.args.as_slice();
                    #body
                }
                #krate::Value::Constructor(__con) => #wrong_con_err,
                _ => #wrong_kind_err,
            }
        }
    }
}

fn emit_decode_err(
    msg_expr: &TokenStream,
    mode: DecodeMode,
    collect_all: bool,
    krate: &TokenStream,
) -> TokenStream {
    let err = if mode.is_spanned() {
        quote! { #krate::DecodeError::new(#msg_expr).with_span(value.span) }
    } else {
        quote! { #krate::DecodeError::new(#msg_expr) }
    };
    if collect_all {
        quote! { ::core::result::Result::Err(#krate::DecodeErrors::from(#err)) }
    } else {
        quote! { ::core::result::Result::Err(#err) }
    }
}

fn emit_unexpected_err(
    expected_label: &str,
    mode: DecodeMode,
    collect_all: bool,
    krate: &TokenStream,
) -> TokenStream {
    let err = if mode.is_spanned() {
        quote! { #krate::DecodeError::unexpected_spanned(value, #expected_label) }
    } else {
        quote! { #krate::DecodeError::unexpected(value, #expected_label) }
    };
    if collect_all {
        quote! { ::core::result::Result::Err(#krate::DecodeErrors::from(#err)) }
    } else {
        quote! { ::core::result::Result::Err(#err) }
    }
}

fn format_full_con(module: &[String], con: &str) -> String {
    if module.is_empty() {
        con.to_owned()
    } else {
        format!("{}.{con}", module.join("."))
    }
}

fn validate_enum_variants(variants: &Punctuated<Variant, Token![,]>) -> syn::Result<()> {
    let mut seen = HashSet::new();
    for variant in variants {
        let v_ident = &variant.ident;
        let v_attrs = parse_variant_attrs(&variant.attrs)?;
        let (con_name, con_span) = v_attrs
            .rename
            .unwrap_or_else(|| (strip_raw_ident(v_ident), v_ident.span()));
        validate_con_name(&con_name, con_span)?;
        if !seen.insert(con_name.clone()) {
            return Err(syn::Error::new(
                con_span,
                format!("duplicate constructor name `{con_name}` in enum"),
            ));
        }
        for (alias, span) in &v_attrs.aliases {
            validate_con_name(alias, *span)?;
            if !seen.insert(alias.clone()) {
                return Err(syn::Error::new(
                    *span,
                    format!("duplicate constructor alias `{alias}` in enum"),
                ));
            }
        }
    }
    Ok(())
}

fn register_unique_field_names(
    primary: &str,
    primary_span: Span,
    aliases: &[(String, Span)],
    seen: &mut HashSet<String>,
) -> syn::Result<()> {
    if !seen.insert(primary.to_owned()) {
        return Err(syn::Error::new(
            primary_span,
            format!("duplicate FLN record field name `{primary}`"),
        ));
    }
    for (alias, span) in aliases {
        if !is_valid_record_field(alias) {
            return Err(syn::Error::new(
                *span,
                format!("`{alias}` is not a valid Flick record field label"),
            ));
        }
        if !seen.insert(alias.clone()) {
            return Err(syn::Error::new(
                *span,
                format!("duplicate FLN record field alias `{alias}`"),
            ));
        }
    }
    Ok(())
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
            if meta.path.is_ident("transparent") {
                if is_enum {
                    return Err(meta.error("`transparent` attribute applies to structs, not enums"));
                }
                out.transparent = true;
                out.transparent_span = Some(
                    meta.path
                        .get_ident()
                        .map_or_else(Span::call_site, Ident::span),
                );
                return Ok(());
            }
            if meta.path.is_ident("constructor") {
                if is_enum {
                    return Err(meta.error("`constructor` attribute applies to structs, not enums"));
                }
                if out.constructor.is_some() {
                    return Err(meta.error("duplicate `constructor` attribute"));
                }
                let lit: LitStr = meta.value()?.parse()?;
                let val = lit.value();
                validate_con_name(&val, lit.span())?;
                out.constructor = Some(val);
                return Ok(());
            }
            if meta.path.is_ident("module") {
                if !out.module.is_empty() {
                    return Err(meta.error("duplicate `module` attribute"));
                }
                let lit: LitStr = meta.value()?.parse()?;
                let val = lit.value();
                if !is_valid_module_name(&val) {
                    return Err(syn::Error::new(
                        lit.span(),
                        format!("`{val}` is not a valid Flick module path (e.g. `App.Config`)"),
                    ));
                }
                out.module = val.split('.').map(str::to_owned).collect();
                out.module_span = Some(lit.span());
                return Ok(());
            }
            if meta.path.is_ident("rename_all") {
                if out.rename_all.is_some() {
                    return Err(meta.error("duplicate `rename_all` attribute"));
                }
                let lit: LitStr = meta.value()?.parse()?;
                out.rename_all = Some(RenameRule::parse(&lit.value(), lit.span())?);
                return Ok(());
            }
            if meta.path.is_ident("crate") {
                if out.crate_path.is_some() {
                    return Err(meta.error("duplicate `crate` attribute"));
                }
                let lit: LitStr = meta.value()?.parse()?;
                let path: Path = lit.parse()?;
                out.crate_path = Some(path);
                return Ok(());
            }
            Err(meta.error("unknown `#[fln(...)]` container attribute"))
        })?;
    }
    Ok(out)
}

fn parse_field_attrs(
    attrs: &[Attribute],
    field_span: Span,
    is_named: bool,
) -> syn::Result<FieldAttrs> {
    let mut out = FieldAttrs::default();
    for attr in attrs {
        if !attr.path().is_ident("fln") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("rename") {
                if !is_named {
                    return Err(meta.error("`rename` attribute applies only to named fields"));
                }
                if out.rename.is_some() {
                    return Err(meta.error("duplicate `rename` attribute"));
                }
                let lit: LitStr = meta.value()?.parse()?;
                out.rename = Some((lit.value(), lit.span()));
                return Ok(());
            }
            if meta.path.is_ident("alias") {
                if !is_named {
                    return Err(meta.error("`alias` attribute applies only to named fields"));
                }
                let lit: LitStr = meta.value()?.parse()?;
                out.aliases.push((lit.value(), lit.span()));
                return Ok(());
            }
            if meta.path.is_ident("default") {
                if out.default_seen {
                    return Err(meta.error("duplicate `default` attribute"));
                }
                out.default_seen = true;
                if meta.input.peek(Token![=]) {
                    let lit: LitStr = meta.value()?.parse()?;
                    let path: ExprPath = lit.parse()?;
                    out.default = FieldDefault::Func(path);
                } else {
                    out.default = FieldDefault::Trait;
                }
                return Ok(());
            }
            if meta.path.is_ident("skip") {
                out.skip = true;
                return Ok(());
            }
            if meta.path.is_ident("skip_if") || meta.path.is_ident("skip_serializing_if") {
                if !is_named {
                    return Err(meta.error("`skip_if` attribute applies only to named fields"));
                }
                if out.skip_if.is_some() {
                    return Err(meta.error("duplicate `skip_if` attribute"));
                }
                let lit: LitStr = meta.value()?.parse()?;
                let path: ExprPath = lit.parse()?;
                out.skip_if = Some(path);
                return Ok(());
            }
            if meta.path.is_ident("flatten") {
                if !is_named {
                    return Err(meta.error("`flatten` attribute applies only to named fields"));
                }
                out.flatten = true;
                return Ok(());
            }
            if meta.path.is_ident("with") {
                if out.with.is_some() {
                    return Err(meta.error("duplicate `with` attribute"));
                }
                let lit: LitStr = meta.value()?.parse()?;
                let path: Path = lit.parse()?;
                out.with = Some(path);
                return Ok(());
            }
            Err(meta.error("unknown `#[fln(...)]` field attribute"))
        })?;
    }
    validate_field_attrs(&out, field_span, is_named)?;
    Ok(out)
}

fn validate_field_attrs(out: &FieldAttrs, field_span: Span, is_named: bool) -> syn::Result<()> {
    if out.skip
        && (out.rename.is_some()
            || !out.aliases.is_empty()
            || out.flatten
            || out.skip_if.is_some()
            || out.with.is_some())
    {
        return Err(syn::Error::new(
            field_span,
            "`#[fln(skip)]` cannot be combined with `rename`, `alias`, `flatten`, `skip_if`, or `with`",
        ));
    }
    if out.flatten
        && (out.rename.is_some()
            || !out.aliases.is_empty()
            || !matches!(out.default, FieldDefault::None)
            || out.with.is_some())
    {
        return Err(syn::Error::new(
            field_span,
            "`#[fln(flatten)]` cannot be combined with `rename`, `alias`, `default`, or `with`",
        ));
    }
    if !is_named && !out.skip && !matches!(out.default, FieldDefault::None) {
        return Err(syn::Error::new(
            field_span,
            "`#[fln(default)]` on a tuple field is only valid together with `#[fln(skip)]`",
        ));
    }
    Ok(())
}

fn parse_variant_attrs(attrs: &[Attribute]) -> syn::Result<VariantAttrs> {
    let mut out = VariantAttrs::default();
    for attr in attrs {
        if !attr.path().is_ident("fln") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("rename") {
                if out.rename.is_some() {
                    return Err(meta.error("duplicate `rename` attribute"));
                }
                let lit: LitStr = meta.value()?.parse()?;
                out.rename = Some((lit.value(), lit.span()));
                return Ok(());
            }
            if meta.path.is_ident("alias") {
                let lit: LitStr = meta.value()?.parse()?;
                out.aliases.push((lit.value(), lit.span()));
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
    let (name, span) = if let Some((explicit, rename_span)) = &attrs.rename {
        (explicit.clone(), *rename_span)
    } else if let Some(rule) = rename_all {
        (rule.apply(stripped), ident.span())
    } else {
        (stripped.to_owned(), ident.span())
    };
    if !is_valid_record_field(&name) {
        return Err(syn::Error::new(
            span,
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
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len() + 4);
    for (idx, &ch) in chars.iter().enumerate() {
        if ch.is_ascii_uppercase() {
            let prev_is_lower_or_digit =
                idx > 0 && (chars[idx - 1].is_ascii_lowercase() || chars[idx - 1].is_ascii_digit());
            let next_is_lower = chars.get(idx + 1).is_some_and(char::is_ascii_lowercase);
            let prev_is_upper = idx > 0 && chars[idx - 1].is_ascii_uppercase();
            if prev_is_lower_or_digit || (prev_is_upper && next_is_lower) {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn to_camel_case(s: &str) -> String {
    let leading_underscores = s.bytes().take_while(|&b| b == b'_').count();
    let rest = &s[leading_underscores..];
    let mut out = String::with_capacity(s.len());
    for _ in 0..leading_underscores {
        out.push('_');
    }
    let mut upper_next = false;
    let mut started = false;
    for ch in rest.chars() {
        if ch == '_' {
            upper_next = started;
        } else if upper_next {
            out.push(ch.to_ascii_uppercase());
            upper_next = false;
            started = true;
        } else if !started {
            out.push(ch.to_ascii_lowercase());
            started = true;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_conversion_handles_acronyms_and_leading_underscores() {
        assert_eq!(to_snake_case("hostName"), "host_name");
        assert_eq!(to_snake_case("HTTPServer"), "http_server");
        assert_eq!(to_snake_case("myHTTPUrl"), "my_http_url");
        assert_eq!(to_snake_case("HTML5Parser"), "html5_parser");
        assert_eq!(to_snake_case("already_snake"), "already_snake");

        assert_eq!(to_camel_case("host_name"), "hostName");
        assert_eq!(to_camel_case("_foo_bar"), "_fooBar");
        assert_eq!(to_camel_case("__private_key"), "__privateKey");
        assert_eq!(to_camel_case("Simple"), "simple");

        assert_eq!(to_pascal_case("host_name"), "HostName");
        assert_eq!(to_pascal_case("_foo_bar"), "FooBar");
    }

    #[test]
    fn raw_ident_field_name_strips_prefix() {
        let ident = format_ident!("r#struct");
        let name = resolve_field_name(&ident, &FieldAttrs::default(), None).expect("valid label");
        assert_eq!(name, "struct");
        let camel = resolve_field_name(&ident, &FieldAttrs::default(), Some(RenameRule::Camel))
            .expect("valid camel label");
        assert_eq!(camel, "struct");

        // `type` is a Flick keyword, so stripping `r#` still rejects it as an invalid field label.
        let kw_ident = format_ident!("r#type");
        assert!(resolve_field_name(&kw_ident, &FieldAttrs::default(), None).is_err());
    }

    #[test]
    fn constructor_validation_checks_uppercase_start() {
        assert!(validate_con_name("Foo", Span::call_site()).is_ok());
        assert!(validate_con_name("Foo_1", Span::call_site()).is_ok());
        assert!(validate_con_name("foo", Span::call_site()).is_err());
        assert!(validate_con_name("", Span::call_site()).is_err());
    }
}

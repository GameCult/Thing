use std::collections::HashSet;

use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::{Data, DeriveInput, Fields, LitBool, LitFloat, LitInt, LitStr, Token, parse::ParseStream, parse_macro_input};

#[proc_macro_derive(ThingFields, attributes(thing, cultcache))]
pub fn derive_thing_fields(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match expand_thing_fields(input) {
        Ok(tokens) => tokens.into(),
        Err(err) => err.to_compile_error().into(),
    }
}

#[proc_macro_derive(ThingChoice, attributes(thing))]
pub fn derive_thing_choice(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match expand_thing_choice(input) {
        Ok(tokens) => tokens.into(),
        Err(err) => err.to_compile_error().into(),
    }
}

/// Exact `cultcache-rs-derive` `member_name` rule:
/// strip `r#`, split on `_`, uppercase first char of each part, join.
fn member_name(ident: &syn::Ident) -> String {
    let raw = ident.to_string();
    let raw = raw.strip_prefix("r#").unwrap_or(&raw);
    raw.split('_')
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect::<String>(),
                None => String::new(),
            }
        })
        .collect()
}

fn humanize_ident(ident: &syn::Ident) -> String {
    let raw = ident.to_string();
    let raw = raw.strip_prefix("r#").unwrap_or(&raw);
    let mut words = Vec::new();
    for part in raw.split('_').filter(|p| !p.is_empty()) {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            words.push(first.to_uppercase().chain(chars).collect::<String>());
        }
    }
    if words.is_empty() { raw.to_string() } else { words.join(" ") }
}

fn pascal_to_snake(name: &str) -> String {
    let mut out = String::new();
    for (idx, ch) in name.chars().enumerate() {
        if ch.is_uppercase() {
            if idx > 0 {
                out.push('_');
            }
            out.extend(ch.to_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn humanize_pascal(name: &str) -> String {
    let mut out = String::new();
    for (idx, ch) in name.chars().enumerate() {
        if ch.is_uppercase() && idx > 0 {
            out.push(' ');
        }
        out.push(ch);
    }
    out
}

fn parse_signed_number(input: ParseStream<'_>) -> syn::Result<f64> {
    let neg = if input.peek(Token![-]) {
        input.parse::<Token![-]>()?;
        true
    } else {
        false
    };
    let lookahead = input.lookahead1();
    let val = if lookahead.peek(LitFloat) {
        input.parse::<LitFloat>()?.base10_parse::<f64>()?
    } else if lookahead.peek(LitInt) {
        input.parse::<LitInt>()?.base10_parse::<i64>()? as f64
    } else {
        return Err(lookahead.error());
    };
    Ok(if neg { -val } else { val })
}

fn parse_signed_i32(input: ParseStream<'_>) -> syn::Result<i32> {
    let neg = if input.peek(Token![-]) {
        input.parse::<Token![-]>()?;
        true
    } else {
        false
    };
    let lit: LitInt = input.parse()?;
    let mag: i64 = lit.base10_parse()?;
    let val = if neg { -mag } else { mag };
    i32::try_from(val).map_err(|_| syn::Error::new_spanned(&lit, format!("integer {val} is outside i32")))
}

fn parse_flag_or_bool(meta: &syn::meta::ParseNestedMeta<'_>, seen: &mut Option<bool>, name: &str) -> syn::Result<()> {
    if seen.is_some() {
        return Err(meta.error(format!("repeated `{name}` in #[thing(...)]")));
    }
    let val = if meta.input.peek(Token![=]) {
        meta.value()?.parse::<LitBool>()?.value()
    } else {
        true
    };
    *seen = Some(val);
    Ok(())
}

struct FieldThingAttrs {
    label: Option<String>,
    range: Option<(f64, f64)>,
    step: Option<f64>,
    multiline: Option<bool>,
    readonly: Option<bool>,
    hidden: Option<bool>,
    no_inspect: Option<bool>,
    order: Option<i32>,
    placeholder: Option<String>,
    precision: Option<u16>,
    choice: Option<bool>,
}

impl FieldThingAttrs {
    fn parse(attrs: &[syn::Attribute]) -> syn::Result<Self> {
        let mut out = Self {
            label: None,
            range: None,
            step: None,
            multiline: None,
            readonly: None,
            hidden: None,
            no_inspect: None,
            order: None,
            placeholder: None,
            precision: None,
            choice: None,
        };
        for attr in attrs.iter().filter(|a| a.path().is_ident("thing")) {
            attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("label") {
                    if out.label.is_some() {
                        return Err(meta.error("repeated `label` in #[thing(...)]"));
                    }
                    let lit: LitStr = meta.value()?.parse()?;
                    out.label = Some(lit.value());
                    Ok(())
                } else if meta.path.is_ident("placeholder") {
                    if out.placeholder.is_some() {
                        return Err(meta.error("repeated `placeholder` in #[thing(...)]"));
                    }
                    let lit: LitStr = meta.value()?.parse()?;
                    out.placeholder = Some(lit.value());
                    Ok(())
                } else if meta.path.is_ident("range") {
                    if out.range.is_some() {
                        return Err(meta.error("repeated `range` in #[thing(...)]"));
                    }
                    let buf = meta.value()?;
                    let lo = parse_signed_number(buf)?;
                    buf.parse::<Token![..=]>()?;
                    let hi = parse_signed_number(buf)?;
                    if !lo.is_finite() || !hi.is_finite() || lo >= hi {
                        return Err(meta.error(format!("invalid range {lo}..={hi}: bounds must be finite with lo < hi")));
                    }
                    out.range = Some((lo, hi));
                    Ok(())
                } else if meta.path.is_ident("step") {
                    if out.step.is_some() {
                        return Err(meta.error("repeated `step` in #[thing(...)]"));
                    }
                    let step = parse_signed_number(meta.value()?)?;
                    if !step.is_finite() || step <= 0.0 {
                        return Err(meta.error(format!("invalid step {step}: must be finite and > 0")));
                    }
                    out.step = Some(step);
                    Ok(())
                } else if meta.path.is_ident("order") {
                    if out.order.is_some() {
                        return Err(meta.error("repeated `order` in #[thing(...)]"));
                    }
                    out.order = Some(parse_signed_i32(meta.value()?)?);
                    Ok(())
                } else if meta.path.is_ident("precision") {
                    if out.precision.is_some() {
                        return Err(meta.error("repeated `precision` in #[thing(...)]"));
                    }
                    let lit: LitInt = meta.value()?.parse()?;
                    out.precision = Some(lit.base10_parse::<u16>()?);
                    Ok(())
                } else if meta.path.is_ident("multiline") {
                    parse_flag_or_bool(&meta, &mut out.multiline, "multiline")
                } else if meta.path.is_ident("readonly") {
                    parse_flag_or_bool(&meta, &mut out.readonly, "readonly")
                } else if meta.path.is_ident("hidden") {
                    parse_flag_or_bool(&meta, &mut out.hidden, "hidden")
                } else if meta.path.is_ident("no_inspect") {
                    parse_flag_or_bool(&meta, &mut out.no_inspect, "no_inspect")
                } else if meta.path.is_ident("choice") {
                    parse_flag_or_bool(&meta, &mut out.choice, "choice")
                } else {
                    Err(meta.error("unsupported #[thing(...)] field attribute"))
                }
            })?;
        }
        Ok(out)
    }
}

fn skip_cultcache_meta_value(meta: &syn::meta::ParseNestedMeta<'_>) -> syn::Result<()> {
    if meta.input.peek(Token![=]) {
        let _: syn::Expr = meta.value()?.parse()?;
    } else if meta.input.peek(syn::token::Paren) {
        let content;
        syn::parenthesized!(content in meta.input);
        let _: proc_macro2::TokenStream = content.parse()?;
    }
    Ok(())
}

fn has_cultcache_type(attrs: &[syn::Attribute]) -> syn::Result<bool> {
    let mut found = false;
    for attr in attrs.iter().filter(|a| a.path().is_ident("cultcache")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("type") {
                found = true;
                let _: LitStr = meta.value()?.parse()?;
                Ok(())
            } else {
                skip_cultcache_meta_value(&meta)
            }
        })?;
    }
    Ok(found)
}

fn field_cultcache_key(attrs: &[syn::Attribute]) -> syn::Result<Option<u32>> {
    let mut key: Option<u32> = None;
    for attr in attrs.iter().filter(|a| a.path().is_ident("cultcache")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("key") {
                if key.is_some() {
                    return Err(meta.error("repeated `key` in #[cultcache(...)]"));
                }
                let lit: LitInt = meta.value()?.parse()?;
                let slot: usize = lit.base10_parse()?;
                if slot > 65535 {
                    return Err(syn::Error::new_spanned(&lit, format!("slot key {slot} is outside 0..=65535")));
                }
                key = Some(slot as u32);
                Ok(())
            } else {
                skip_cultcache_meta_value(&meta)
            }
        })?;
    }
    Ok(key)
}

struct ParsedField {
    ident: syn::Ident,
    vis: syn::Visibility,
    ty: syn::Type,
    step_expr: proc_macro2::TokenStream,
    const_ident: syn::Ident,
    variant_ident: syn::Ident,
    label: String,
    range: Option<(f64, f64)>,
    step_val: Option<f64>,
    multiline: bool,
    readonly: bool,
    hidden: bool,
    no_inspect: bool,
    order: i32,
    decl_index: usize,
    placeholder: Option<String>,
    precision: Option<u16>,
    is_choice: bool,
}

fn expand_thing_fields(input: DeriveInput) -> syn::Result<proc_macro2::TokenStream> {
    let struct_ident = input.ident.clone();
    let struct_vis = input.vis.clone();
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(&struct_ident, "ThingFields derive does not support generics"));
    }

    let mut struct_no_inspect = false;
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("thing")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("no_inspect") {
                if struct_no_inspect {
                    return Err(meta.error("repeated `no_inspect` in #[thing(...)]"));
                }
                struct_no_inspect = true;
                Ok(())
            } else {
                Err(meta.error("unsupported struct #[thing(...)] attribute (expected `no_inspect`)"))
            }
        })?;
    }

    let fields = match input.data {
        Data::Struct(data) => match data.fields {
            Fields::Named(named) => named.named,
            _ => return Err(syn::Error::new_spanned(&struct_ident, "ThingFields derive requires a struct with named fields")),
        },
        _ => return Err(syn::Error::new_spanned(&struct_ident, "ThingFields derive requires a struct")),
    };

    let is_db_entry = has_cultcache_type(&input.attrs)?;
    let mut seen_slots = HashSet::new();
    let mut parsed_fields = Vec::with_capacity(fields.len());

    for (decl_index, field) in fields.into_iter().enumerate() {
        let field_ident = field.ident.expect("named field");
        let attrs = FieldThingAttrs::parse(&field.attrs)?;

        let step_expr = if is_db_entry {
            let name = member_name(&field_ident);
            quote! { ::thing_contract::authoring::FieldStep::Name(#name) }
        } else {
            let slot = field_cultcache_key(&field.attrs)?.ok_or_else(|| {
                syn::Error::new_spanned(
                    &field_ident,
                    "ThingFields on a CultSlots struct (without #[cultcache(type = ...)]) requires #[cultcache(key = N)]",
                )
            })?;
            if !seen_slots.insert(slot) {
                return Err(syn::Error::new_spanned(&field_ident, format!("duplicate CultSlots key {slot}")));
            }
            quote! { ::thing_contract::authoring::FieldStep::Index(#slot) }
        };

        let raw = field_ident.to_string();
        let stripped = raw.strip_prefix("r#").unwrap_or(&raw);
        let const_name = stripped.to_ascii_uppercase();
        let const_ident = format_ident!("{}", const_name, span = field_ident.span());
        let variant_ident = format_ident!("{}", member_name(&field_ident), span = field_ident.span());
        let label = attrs.label.unwrap_or_else(|| humanize_ident(&field_ident));

        parsed_fields.push(ParsedField {
            ident: field_ident,
            vis: field.vis,
            ty: field.ty,
            step_expr,
            const_ident,
            variant_ident,
            label,
            range: attrs.range,
            step_val: attrs.step,
            multiline: attrs.multiline.unwrap_or(false),
            readonly: attrs.readonly.unwrap_or(false),
            hidden: attrs.hidden.unwrap_or(false),
            no_inspect: attrs.no_inspect.unwrap_or(false),
            order: attrs.order.unwrap_or(decl_index as i32),
            decl_index,
            placeholder: attrs.placeholder,
            precision: attrs.precision,
            is_choice: attrs.choice.unwrap_or(false),
        });
    }

    let field_consts = parsed_fields.iter().map(|f| {
        let vis = &f.vis;
        let const_ident = &f.const_ident;
        let ty = &f.ty;
        let step_expr = &f.step_expr;
        let label = &f.label;
        let range_expr = match f.range {
            Some((lo, hi)) => quote! { ::core::option::Option::Some((#lo, #hi)) },
            None => quote! { ::core::option::Option::None },
        };
        let step_val_expr = match f.step_val {
            Some(s) => quote! { ::core::option::Option::Some(#s) },
            None => quote! { ::core::option::Option::None },
        };
        let multiline = f.multiline;
        let readonly = f.readonly;
        let hidden = f.hidden;
        let order = f.order;
        let placeholder_expr = match &f.placeholder {
            Some(p) => quote! { ::core::option::Option::Some(#p) },
            None => quote! { ::core::option::Option::None },
        };
        let precision_expr = match f.precision {
            Some(p) => quote! { ::core::option::Option::Some(#p) },
            None => quote! { ::core::option::Option::None },
        };
        quote! {
            #vis const #const_ident: ::thing_contract::authoring::FieldRef<Self, #ty> =
                ::thing_contract::authoring::FieldRef::new(
                    #step_expr,
                    ::thing_contract::authoring::FieldMeta {
                        label: #label,
                        range: #range_expr,
                        step: #step_val_expr,
                        multiline: #multiline,
                        readonly: #readonly,
                        hidden: #hidden,
                        order: #order,
                        placeholder: #placeholder_expr,
                        precision: #precision_expr,
                    },
                );
        }
    });

    let numeric_assertions = parsed_fields
        .iter()
        .filter(|f| f.range.is_some() || f.step_val.is_some() || f.precision.is_some())
        .map(|f| {
        let ty = &f.ty;
        let step_check = match f.step_val {
            Some(step) => {
                let is_whole = step.fract() == 0.0;
                quote! {
                    if <#ty as ::thing_contract::authoring::NumericField>::IS_INTEGER && !#is_whole {
                        panic!("fractional #[thing(step = ...)] is not allowed on integer fields");
                    }
                }
            }
            None => quote! {},
        };
        quote! {
            const _: fn() = || {
                fn assert_numeric<__T: ::thing_contract::authoring::NumericField>() {}
                assert_numeric::<#ty>();
            };
            const _: () = {
                #step_check
            };
        }
    });

    let choice_assertions = parsed_fields.iter().filter(|f| f.is_choice).map(|f| {
        let ty = &f.ty;
        quote! {
            const _: fn() = || {
                fn assert_choice<__T: ::thing_contract::authoring::ThingChoice>() {}
                assert_choice::<#ty>();
            };
        }
    });

    let edit_ident = format_ident!("{}Edit", struct_ident);
    let editable_fields: Vec<&ParsedField> = parsed_fields
        .iter()
        .filter(|f| !f.no_inspect && !f.hidden && !f.readonly)
        .collect();

    let edit_variants = editable_fields.iter().map(|f| {
        let variant = &f.variant_ident;
        let ty = &f.ty;
        quote! { #variant(#ty) }
    });

    let inspect_impl = if struct_no_inspect {
        quote! {}
    } else {
        let mut ordered: Vec<&ParsedField> = parsed_fields
            .iter()
            .filter(|f| !f.no_inspect && !f.hidden)
            .collect();
        ordered.sort_by_key(|f| (f.order, f.decl_index));

        let emit_calls = ordered.iter().map(|f| {
            let ty = &f.ty;
            let const_ident = &f.const_ident;
            let slug = f.ident.to_string();
            let slug = slug.strip_prefix("r#").unwrap_or(&slug);
            if f.readonly {
                quote! {
                    <#ty as ::thing_contract::authoring::ReadonlyInspectField>::emit_readonly(
                        emitter,
                        source,
                        Self::#const_ident.step,
                        Self::#const_ident.meta,
                        #slug,
                    );
                }
            } else {
                let variant = &f.variant_ident;
                quote! {
                    <#ty as ::thing_contract::authoring::InspectInputField>::emit_editable(
                        emitter,
                        source,
                        Self::#const_ident.step,
                        Self::#const_ident.meta,
                        #slug,
                        #edit_ident::#variant,
                    );
                }
            }
        });

        quote! {
            #[derive(::core::clone::Clone, ::core::fmt::Debug, ::core::cmp::PartialEq)]
            #struct_vis enum #edit_ident {
                #(#edit_variants,)*
            }

            impl ::thing_contract::authoring::ThingInspect for #struct_ident {
                type Edit = #edit_ident;

                fn inspect_fields<'a>(
                    source: &::thing_contract::authoring::StateSource,
                    emitter: &mut ::thing_contract::authoring::InspectEmitter<'a, Self::Edit>,
                ) {
                    #(#emit_calls)*
                }
            }
        }
    };

    Ok(quote! {
        impl #struct_ident {
            #(#field_consts)*
        }

        #(#numeric_assertions)*
        #(#choice_assertions)*

        #inspect_impl
    })
}

struct ChoiceVariant {
    ident: syn::Ident,
    wire: String,
    label: String,
}

fn expand_thing_choice(input: DeriveInput) -> syn::Result<proc_macro2::TokenStream> {
    let ident = input.ident.clone();
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(&ident, "ThingChoice derive does not support generics"));
    }
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("thing")) {
        return Err(syn::Error::new_spanned(
            attr,
            "unsupported #[thing(...)] enum attribute on ThingChoice",
        ));
    }
    let Data::Enum(data) = input.data else {
        return Err(syn::Error::new_spanned(&ident, "ThingChoice derive requires an enum"));
    };
    if data.variants.is_empty() {
        return Err(syn::Error::new_spanned(&ident, "ThingChoice derive requires a non-empty enum"));
    }

    let mut variants = Vec::with_capacity(data.variants.len());
    let mut seen_wires = HashSet::new();

    for variant in data.variants {
        if !matches!(variant.fields, Fields::Unit) {
            return Err(syn::Error::new_spanned(&variant.ident, "ThingChoice variants must be unit variants"));
        }
        let mut wire: Option<String> = None;
        let mut label: Option<String> = None;
        for attr in variant.attrs.iter().filter(|a| a.path().is_ident("thing")) {
            attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("wire") {
                    if wire.is_some() {
                        return Err(meta.error("repeated `wire` in #[thing(...)]"));
                    }
                    let lit: LitStr = meta.value()?.parse()?;
                    wire = Some(lit.value());
                    Ok(())
                } else if meta.path.is_ident("label") {
                    if label.is_some() {
                        return Err(meta.error("repeated `label` in #[thing(...)]"));
                    }
                    let lit: LitStr = meta.value()?.parse()?;
                    label = Some(lit.value());
                    Ok(())
                } else {
                    Err(meta.error("unsupported #[thing(...)] variant attribute (expected `wire` or `label`)"))
                }
            })?;
        }

        let v_name = variant.ident.to_string();
        let v_stripped = v_name.strip_prefix("r#").unwrap_or(&v_name);
        let wire = wire.unwrap_or_else(|| pascal_to_snake(v_stripped));
        let label = label.unwrap_or_else(|| humanize_pascal(v_stripped));

        if !seen_wires.insert(wire.clone()) {
            return Err(syn::Error::new_spanned(&variant.ident, format!("duplicate ThingChoice wire value \"{wire}\"")));
        }

        variants.push(ChoiceVariant { ident: variant.ident, wire, label });
    }

    let all_items = variants.iter().map(|v| {
        let v_ident = &v.ident;
        quote! { Self::#v_ident }
    });
    let as_wire_arms = variants.iter().map(|v| {
        let v_ident = &v.ident;
        let w = &v.wire;
        quote! { Self::#v_ident => #w }
    });
    let from_wire_arms = variants.iter().map(|v| {
        let v_ident = &v.ident;
        let w = &v.wire;
        quote! { #w => ::core::option::Option::Some(Self::#v_ident) }
    });
    let label_arms = variants.iter().map(|v| {
        let v_ident = &v.ident;
        let l = &v.label;
        quote! { Self::#v_ident => #l }
    });
    let wire_strs: Vec<&str> = variants.iter().map(|v| v.wire.as_str()).collect();

    Ok(quote! {
        impl ::thing_contract::authoring::ThingChoice for #ident {
            const ALL: &'static [Self] = &[#(#all_items),*];

            fn as_wire(&self) -> &'static str {
                match self {
                    #(#as_wire_arms,)*
                }
            }

            fn from_wire(wire: &str) -> ::core::option::Option<Self> {
                match wire {
                    #(#from_wire_arms,)*
                    _ => ::core::option::Option::None,
                }
            }

            fn label(&self) -> &'static str {
                match self {
                    #(#label_arms,)*
                }
            }
        }

        impl ::thing_contract::authoring::__cultcache::CultTypeName for #ident {
            fn cult_type_name() -> ::std::string::String {
                ::std::string::String::from("System.String")
            }
        }

        impl ::thing_contract::authoring::__serde::Serialize for #ident {
            fn serialize<__S>(&self, serializer: __S) -> ::core::result::Result<__S::Ok, __S::Error>
            where
                __S: ::thing_contract::authoring::__serde::Serializer,
            {
                serializer.serialize_str(::thing_contract::authoring::ThingChoice::as_wire(self))
            }
        }

        impl<'de> ::thing_contract::authoring::__serde::Deserialize<'de> for #ident {
            fn deserialize<__D>(deserializer: __D) -> ::core::result::Result<Self, __D::Error>
            where
                __D: ::thing_contract::authoring::__serde::Deserializer<'de>,
            {
                let value = <::std::string::String as ::thing_contract::authoring::__serde::Deserialize>::deserialize(deserializer)?;
                <Self as ::thing_contract::authoring::ThingChoice>::from_wire(&value)
                    .ok_or_else(|| ::thing_contract::authoring::__serde::de::Error::unknown_variant(&value, &[#(#wire_strs),*]))
            }
        }

        impl ::thing_contract::authoring::BindText for #ident {}

        impl ::thing_contract::authoring::InputFieldType for #ident {
            fn build_control(
                node_id: ::thing_contract::NodeId,
                bind: ::thing_contract::Bind,
                _meta: ::core::option::Option<::thing_contract::authoring::FieldMeta>,
                on_change: ::thing_contract::CommandRef,
            ) -> ::thing_contract::Node {
                ::thing_contract::Node::Select(::thing_contract::SelectNode {
                    common: ::thing_contract::NodeCommon {
                        id: node_id,
                        visible: ::thing_contract::BoolSource::Literal(::thing_contract::BoolLiteral { value: true }),
                        a11y_label: ::core::option::Option::None,
                        hit_mode: ::thing_contract::HitMode::Auto,
                    },
                    options: ::thing_contract::OptionList::Literal(::thing_contract::LiteralOptions {
                        options: <Self as ::thing_contract::authoring::ThingChoice>::options(),
                    }),
                    value: bind,
                    on_change,
                })
            }

            fn from_input_value(value: &::thing_contract::InputValue) -> ::core::result::Result<Self, ::std::string::String> {
                let raw = match value {
                    ::thing_contract::InputValue::Choice(c) => c.value.as_str(),
                    ::thing_contract::InputValue::Text(t) => t.value.as_str(),
                    _ => return ::core::result::Result::Err(::std::string::String::from("expected choice input")),
                };
                <Self as ::thing_contract::authoring::ThingChoice>::from_wire(raw)
                    .ok_or_else(|| format!("unknown choice '{raw}'"))
            }
        }

        impl ::thing_contract::authoring::ReadonlyInspectField for #ident {
            fn emit_readonly<__Edit: 'static>(
                emitter: &mut ::thing_contract::authoring::InspectEmitter<'_, __Edit>,
                source: &::thing_contract::authoring::StateSource,
                step: ::thing_contract::authoring::FieldStep,
                meta: ::thing_contract::authoring::FieldMeta,
                slug: &str,
            ) {
                emitter.emit_readonly_text(source, step, meta, slug, ::core::option::Option::None);
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use syn::parse_quote;

    #[test]
    fn cultcache_attr_order_handles_schema_type_name_and_field_attrs() {
        let schema_first: DeriveInput = parse_quote! {
            #[cultcache(schema = "s.v1", global, type = "s.v1",)]
            struct SchemaFirst {
                #[cultcache(index = "idx", key = 0)]
                title: String,
            }
        };
        let out = expand_thing_fields(schema_first).unwrap().to_string();
        assert!(out.contains("FieldStep :: Name (\"Title\")"));

        let type_name_first: DeriveInput = parse_quote! {
            #[cultcache(type_name = "Foo", type = "s.v1")]
            struct TypeNameFirst {
                #[cultcache(key = 0)]
                title: String,
            }
        };
        let out = expand_thing_fields(type_name_first).unwrap().to_string();
        assert!(out.contains("FieldStep :: Name (\"Title\")"));

        let bytes_first_slot: DeriveInput = parse_quote! {
            struct BytesFirstSlot {
                #[cultcache(bytes, index = "lbl", key = 2)]
                label: String,
            }
        };
        let out = expand_thing_fields(bytes_first_slot).unwrap().to_string();
        assert!(out.contains("FieldStep :: Index (2u32)"));
    }

    #[test]
    fn signed_numbers_and_orders_preserve_negative_sign() {
        let input: DeriveInput = parse_quote! {
            #[cultcache(type = "s.v1")]
            struct Signed {
                #[thing(range = -10.5..=-1.5, order = -7)]
                temp: f64,
            }
        };
        let out = expand_thing_fields(input).unwrap().to_string();
        assert!(out.contains("- 10.5f64"));
        assert!(out.contains("- 1.5f64"));
        assert!(out.contains("order : - 7i32"));
    }

    #[test]
    fn range_and_step_validation_rejects_degenerate_and_non_finite() {
        for bad_range in [
            quote!(range = 5.0..=5.0),
            quote!(range = 6.0..=5.0),
            quote!(range = 1e400..=1.0),
            quote!(range = 0.0..=1e400),
        ] {
            let input: DeriveInput = parse_quote! {
                #[cultcache(type = "s.v1")]
                struct BadRange {
                    #[thing(#bad_range)]
                    x: f64,
                }
            };
            assert!(expand_thing_fields(input).is_err(), "expected err for {bad_range}");
        }

        for bad_step in [quote!(step = 0.0), quote!(step = -0.5), quote!(step = 1e400)] {
            let input: DeriveInput = parse_quote! {
                #[cultcache(type = "s.v1")]
                struct BadStep {
                    #[thing(#bad_step)]
                    x: f64,
                }
            };
            assert!(expand_thing_fields(input).is_err(), "expected err for {bad_step}");
        }

        let frac_int: DeriveInput = parse_quote! {
            #[cultcache(type = "s.v1")]
            struct FracInt {
                #[thing(step = 0.5)]
                count: i64,
            }
        };
        let out = expand_thing_fields(frac_int).unwrap().to_string();
        assert!(out.contains("IS_INTEGER && ! false"));

        let whole_int: DeriveInput = parse_quote! {
            #[cultcache(type = "s.v1")]
            struct WholeInt {
                #[thing(step = 1.0)]
                count: i64,
            }
        };
        let out = expand_thing_fields(whole_int).unwrap().to_string();
        assert!(out.contains("IS_INTEGER && ! true"));
    }

    #[test]
    fn cult_slots_key_bounds_and_editable_variants() {
        let max_slot: DeriveInput = parse_quote! {
            struct MaxSlot {
                #[cultcache(key = 65535)]
                a: String,
            }
        };
        assert!(expand_thing_fields(max_slot).is_ok());

        for bad_slot in [65536u32, 65537u32] {
            let lit = syn::LitInt::new(&bad_slot.to_string(), proc_macro2::Span::call_site());
            let over: DeriveInput = parse_quote! {
                struct OverSlot {
                    #[cultcache(key = #lit)]
                    a: String,
                }
            };
            assert!(expand_thing_fields(over).is_err(), "expected err for slot {bad_slot}");
        }

        let vis: DeriveInput = parse_quote! {
            #[cultcache(type = "s.v1")]
            struct VisTest {
                editable: String,
                #[thing(no_inspect)]
                skipped: String,
                #[thing(hidden)]
                secret: String,
                #[thing(readonly)]
                ro: String,
            }
        };
        let out = expand_thing_fields(vis).unwrap().to_string();
        assert!(out.contains("Editable (String)"));
        assert!(!out.contains("Skipped (String)"));
        assert!(!out.contains("Secret (String)"));
        assert!(!out.contains("Ro (String)"));
    }

    #[test]
    fn thing_choice_rejects_enum_thing_attrs() {
        let bad: DeriveInput = parse_quote! {
            #[thing(no_inspect)]
            enum BadChoice {
                A,
            }
        };
        assert!(expand_thing_choice(bad).is_err());
    }
}

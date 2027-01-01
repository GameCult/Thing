use std::collections::HashSet;

use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::{Data, DeriveInput, Fields, LitInt, LitStr, Token, parse_macro_input};

#[proc_macro_derive(Fields, attributes(cultcache, thing))]
pub fn derive_fields(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match expand_fields(input) {
        Ok(tokens) => tokens.into(),
        Err(err) => err.to_compile_error().into(),
    }
}

/// Thin Thing 3 alias for `#[derive(Fields)]` so `thing-yggdrasil-dash` / Cut 4b migration is painless.
#[proc_macro_derive(ThingFields, attributes(cultcache, thing))]
pub fn derive_thing_fields(input: TokenStream) -> TokenStream {
    derive_fields(input)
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

fn skip_meta_value(meta: &syn::meta::ParseNestedMeta<'_>) -> syn::Result<()> {
    if meta.input.peek(Token![=]) {
        let _: syn::Expr = meta.value()?.parse()?;
    } else if meta.input.peek(syn::token::Paren) {
        let content;
        syn::parenthesized!(content in meta.input);
        let _: proc_macro2::TokenStream = content.parse()?;
    }
    Ok(())
}

struct StructCultAttrs {
    entry_type: Option<String>,
    schema: Option<String>,
}

fn parse_struct_cult_attrs(attrs: &[syn::Attribute]) -> syn::Result<StructCultAttrs> {
    let mut out = StructCultAttrs { entry_type: None, schema: None };
    for attr in attrs.iter().filter(|a| a.path().is_ident("cultcache")) {
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("type") {
                let lit: LitStr = meta.value()?.parse()?;
                out.entry_type = Some(lit.value());
                Ok(())
            } else if meta.path.is_ident("schema") {
                let lit: LitStr = meta.value()?.parse()?;
                out.schema = Some(lit.value());
                Ok(())
            } else {
                skip_meta_value(&meta)
            }
        })?;
    }
    Ok(out)
}

struct CultFieldAttrs {
    key: Option<u32>,
    bytes: bool,
    is_name: bool,
    index_alias: Option<String>,
    type_name: Option<String>,
}

impl CultFieldAttrs {
    fn parse(attrs: &[syn::Attribute], ident: &syn::Ident) -> syn::Result<Self> {
        let mut out = Self {
            key: None,
            bytes: false,
            is_name: false,
            index_alias: None,
            type_name: None,
        };
        for attr in attrs.iter().filter(|a| a.path().is_ident("cultcache")) {
            attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("key") {
                    if out.key.is_some() {
                        return Err(meta.error("repeated `key` in #[cultcache(...)]"));
                    }
                    let lit: LitInt = meta.value()?.parse()?;
                    let slot: usize = lit.base10_parse()?;
                    if slot > 65535 {
                        return Err(syn::Error::new_spanned(
                            &lit,
                            format!("slot key {slot} is outside 0..=65535"),
                        ));
                    }
                    out.key = Some(slot as u32);
                    Ok(())
                } else if meta.path.is_ident("bytes") {
                    out.bytes = true;
                    Ok(())
                } else if meta.path.is_ident("name") {
                    out.is_name = true;
                    Ok(())
                } else if meta.path.is_ident("index") {
                    let alias = if meta.input.peek(Token![=]) {
                        meta.value()?.parse::<LitStr>()?.value()
                    } else {
                        String::new()
                    };
                    out.index_alias = Some(if alias.trim().is_empty() {
                        ident.to_string()
                    } else {
                        alias
                    });
                    Ok(())
                } else if meta.path.is_ident("type_name") {
                    let lit: LitStr = meta.value()?.parse()?;
                    out.type_name = Some(lit.value());
                    Ok(())
                } else {
                    skip_meta_value(&meta)
                }
            })?;
        }
        Ok(out)
    }
}

struct ParsedField {
    vis: syn::Visibility,
    ty: syn::Type,
    const_ident: syn::Ident,
    step_expr: proc_macro2::TokenStream,
    slot: u32,
    decl_index: usize,
    member: String,
    cult: CultFieldAttrs,
}

fn match_canonical_generic_path<'a>(
    ty: &'a syn::Type,
    allowed_paths: &[&[&str]],
) -> Option<&'a syn::AngleBracketedGenericArguments> {
    let syn::Type::Path(type_path) = ty else {
        return None;
    };
    if type_path.qself.is_some() {
        return None;
    }
    let segments: Vec<&syn::PathSegment> = type_path.path.segments.iter().collect();
    let (last, _) = segments.split_last()?;
    let syn::PathArguments::AngleBracketed(args) = &last.arguments else {
        return None;
    };
    let is_match = allowed_paths.iter().any(|allowed| {
        if allowed.len() == 1 && type_path.path.leading_colon.is_some() {
            return false;
        }
        allowed.len() == segments.len()
            && allowed
                .iter()
                .zip(segments.iter())
                .all(|(expected, seg)| seg.ident == *expected)
    });
    if is_match { Some(args) } else { None }
}

fn unwrap_canonical_option(ty: &syn::Type) -> Option<&syn::Type> {
    const OPTION_PATHS: &[&[&str]] = &[
        &["Option"],
        &["std", "option", "Option"],
        &["core", "option", "Option"],
    ];
    let args = match_canonical_generic_path(ty, OPTION_PATHS)?;
    if args.args.len() != 1 {
        return None;
    }
    match args.args.first()? {
        syn::GenericArgument::Type(inner) => Some(inner),
        _ => None,
    }
}

fn is_vec_type(mut ty: &syn::Type) -> bool {
    const VEC_PATHS: &[&[&str]] = &[
        &["Vec"],
        &["std", "vec", "Vec"],
        &["alloc", "vec", "Vec"],
    ];
    while let Some(inner) = unwrap_canonical_option(ty) {
        ty = inner;
    }
    match_canonical_generic_path(ty, VEC_PATHS).is_some()
}

fn expand_fields(input: DeriveInput) -> syn::Result<proc_macro2::TokenStream> {
    let struct_ident = input.ident.clone();
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(
            &struct_ident,
            "Fields derive does not support generics",
        ));
    }

    let fields = match input.data {
        Data::Struct(data) => match data.fields {
            Fields::Named(named) => named.named,
            _ => {
                return Err(syn::Error::new_spanned(
                    &struct_ident,
                    "Fields derive requires a struct with named fields",
                ));
            }
        },
        _ => {
            return Err(syn::Error::new_spanned(
                &struct_ident,
                "Fields derive requires a struct",
            ));
        }
    };

    let struct_cult = parse_struct_cult_attrs(&input.attrs)?;
    let is_db_entry = struct_cult.entry_type.is_some();
    let schema_name_impl = if is_db_entry {
        let schema_name = struct_cult
            .schema
            .unwrap_or_else(|| struct_ident.to_string());
        quote! {
            impl ::thing_contract::authoring::StateRecord for #struct_ident {
                const RECORD_SCHEMA: &'static str = #schema_name;
            }
        }
    } else {
        quote! {}
    };
    let mut seen_slots = HashSet::new();
    let mut parsed = Vec::with_capacity(fields.len());

    for (decl_index, field) in fields.into_iter().enumerate() {
        let field_ident = field.ident.expect("named field");
        let cult = CultFieldAttrs::parse(&field.attrs, &field_ident)?;
        let slot = match cult.key {
            Some(k) => {
                if !seen_slots.insert(k) {
                    return Err(syn::Error::new_spanned(
                        &field_ident,
                        format!("duplicate CultSlots key {k}"),
                    ));
                }
                k
            }
            None if !is_db_entry => {
                return Err(syn::Error::new_spanned(
                    &field_ident,
                    "Fields on a CultSlots struct (without #[cultcache(type = ...)]) requires #[cultcache(key = N)]",
                ));
            }
            None => {
                let implicit = decl_index as u32;
                if !seen_slots.insert(implicit) {
                    return Err(syn::Error::new_spanned(
                        &field_ident,
                        format!("duplicate CultSlots implicit key {implicit}"),
                    ));
                }
                implicit
            }
        };

        let member = member_name(&field_ident);
        let step_expr = if is_db_entry {
            quote! { ::thing_contract::authoring::FieldStep::Name(#member) }
        } else {
            quote! { ::thing_contract::authoring::FieldStep::Index(#slot) }
        };

        let raw = field_ident.to_string();
        let stripped = raw.strip_prefix("r#").unwrap_or(&raw);
        let const_ident = format_ident!("{}", stripped.to_ascii_uppercase(), span = field_ident.span());

        parsed.push(ParsedField {
            vis: field.vis,
            ty: field.ty,
            const_ident,
            step_expr,
            slot,
            decl_index,
            member,
            cult,
        });
    }

    let field_consts = parsed.iter().map(|f| {
        let vis = &f.vis;
        let const_ident = &f.const_ident;
        let ty = &f.ty;
        let step_expr = &f.step_expr;
        quote! {
            #vis const #const_ident: ::thing_contract::authoring::FieldRef<Self, #ty> =
                ::thing_contract::authoring::FieldRef::new(#step_expr);
        }
    });

    let mut ordered: Vec<&ParsedField> = parsed.iter().collect();
    ordered.sort_by_key(|f| (f.slot, f.decl_index));

    let member_rows = ordered.iter().map(|f| {
        let slot = f.slot;
        let name = &f.member;
        let ty = &f.ty;
        let type_name = if let Some(explicit) = &f.cult.type_name {
            quote! { ::std::string::String::from(#explicit) }
        } else if f.cult.bytes {
            quote! { ::std::string::String::from("System.Byte[]") }
        } else {
            quote! {{
                use ::thing_contract::authoring::__cultcache::{__NamedType as _, __UnnamedType as _, __TypeNameProbe};
                (&&__TypeNameProbe::<#ty>::new()).__cult_type_name()
            }}
        };
        let is_many = !f.cult.bytes
            && f.cult.type_name.as_deref() != Some("System.Byte[]")
            && is_vec_type(&f.ty);
        let is_name = f.cult.is_name;
        let alias = match &f.cult.index_alias {
            Some(a) => quote! { ::std::option::Option::Some(::std::string::String::from(#a)) },
            None => quote! { ::std::option::Option::None },
        };
        quote! {
            ::thing_contract::wire::CatalogMember {
                slot: #slot,
                member_name: ::std::string::String::from(#name),
                type_name: #type_name,
                is_reference: false,
                is_many: #is_many,
                target_schema_name: ::std::option::Option::None,
                is_name: #is_name,
                index_alias: #alias,
            }
        }
    });

    Ok(quote! {
        impl #struct_ident {
            #(#field_consts)*

            pub fn schema_members() -> ::std::vec::Vec<::thing_contract::wire::CatalogMember> {
                ::std::vec![#(#member_rows),*]
            }
        }

        impl ::thing_contract::authoring::StateSchema for #struct_ident {
            fn schema_members() -> ::std::vec::Vec<::thing_contract::wire::CatalogMember> {
                Self::schema_members()
            }
        }

        #schema_name_impl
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
        let out = expand_fields(schema_first).unwrap().to_string();
        assert!(out.contains("FieldStep :: Name (\"Title\")"));

        let type_name_first: DeriveInput = parse_quote! {
            #[cultcache(type_name = "Foo", type = "s.v1")]
            struct TypeNameFirst {
                #[cultcache(key = 0)]
                title: String,
            }
        };
        let out = expand_fields(type_name_first).unwrap().to_string();
        assert!(out.contains("FieldStep :: Name (\"Title\")"));

        let bytes_first_slot: DeriveInput = parse_quote! {
            struct BytesFirstSlot {
                #[cultcache(bytes, index = "lbl", key = 2)]
                label: String,
            }
        };
        let out = expand_fields(bytes_first_slot).unwrap().to_string();
        assert!(out.contains("FieldStep :: Index (2u32)"));
        assert!(out.contains("System.Byte[]"));
    }

    #[test]
    fn cult_slots_key_bounds_and_duplicate_rejection() {
        let max_slot: DeriveInput = parse_quote! {
            struct MaxSlot {
                #[cultcache(key = 65535)]
                a: String,
            }
        };
        assert!(expand_fields(max_slot).is_ok());

        for bad_slot in [65536u32, 65537u32] {
            let lit = syn::LitInt::new(&bad_slot.to_string(), proc_macro2::Span::call_site());
            let over: DeriveInput = parse_quote! {
                struct OverSlot {
                    #[cultcache(key = #lit)]
                    a: String,
                }
            };
            assert!(expand_fields(over).is_err(), "expected err for slot {bad_slot}");
        }

        let dup: DeriveInput = parse_quote! {
            struct Dup {
                #[cultcache(key = 0)]
                a: String,
                #[cultcache(key = 0)]
                b: String,
            }
        };
        assert!(expand_fields(dup).is_err());
    }

    #[test]
    fn schema_members_sorted_by_slot_and_ignores_thing_no_inspect() {
        let input: DeriveInput = parse_quote! {
            #[cultcache(type = "ygg.host.v1", schema = "ygg.host.v1")]
            #[thing(no_inspect)]
            struct Host {
                #[cultcache(key = 2)]
                pub mem_gb: f64,
                #[cultcache(key = 0)]
                pub cpu_pct: f64,
                #[cultcache(key = 1)]
                pub r#type_label: String,
            }
        };
        let out = expand_fields(input).unwrap().to_string();
        let members_section = &out[out.find("fn schema_members").unwrap()..];
        let cpu_pos = members_section.find("\"CpuPct\"").unwrap();
        let type_pos = members_section.find("\"TypeLabel\"").unwrap();
        let mem_pos = members_section.find("\"MemGb\"").unwrap();
        assert!(cpu_pos < type_pos && type_pos < mem_pos, "slot order: {members_section}");
        assert!(out.contains("pub const CPU_PCT"));
        assert!(out.contains("pub const TYPE_LABEL"));
        assert!(out.contains("pub const MEM_GB"));
    }

    #[test]
    fn default_record_schema_matches_struct_ident_and_implicit_slot_collision_rejected() {
        let default_schema: DeriveInput = parse_quote! {
            #[cultcache(type = "demo.my_state.v1")]
            struct MyState {
                #[cultcache(key = 0)]
                pub count: i64,
            }
        };
        let out = expand_fields(default_schema).unwrap().to_string();
        assert!(out.contains("const RECORD_SCHEMA : & 'static str = \"MyState\""), "{out}");

        let mixed_implicit_dup: DeriveInput = parse_quote! {
            #[cultcache(type = "demo.mixed.v1")]
            struct MixedCollision {
                #[cultcache(key = 1)]
                first: String,
                second: String,
            }
        };
        let err = expand_fields(mixed_implicit_dup).unwrap_err().to_string();
        assert!(err.contains("duplicate CultSlots implicit key 1"), "{err}");
    }

    #[test]
    fn generic_struct_and_missing_cult_slots_key_rejected() {
        let generic: DeriveInput = parse_quote! {
            struct Generic<T> {
                #[cultcache(key = 0)]
                a: T,
            }
        };
        assert!(expand_fields(generic).is_err());

        let missing_key: DeriveInput = parse_quote! {
            struct MissingKey {
                a: String,
            }
        };
        assert!(expand_fields(missing_key).is_err());
    }

    #[test]
    fn vec_fields_emit_is_many_true_while_bytes_and_scalars_emit_false() {
        let input: DeriveInput = parse_quote! {
            #[cultcache(type = "demo.vec.v1", schema = "demo.vec.v1")]
            struct VecParity {
                #[cultcache(key = 0)]
                cpu: f64,
                #[cultcache(key = 1)]
                history: Vec<f64>,
                #[cultcache(key = 2)]
                tags: std::vec::Vec<String>,
                #[cultcache(key = 3, bytes)]
                blob: Vec<u8>,
                #[cultcache(key = 4)]
                opt_nums: Option<Vec<i32>>,
                #[cultcache(key = 5)]
                std_opt_vec: std::option::Option<alloc::vec::Vec<String>>,
                #[cultcache(key = 6)]
                custom_vec: custom::Vec<i32>,
            }
        };
        let out = expand_fields(input).unwrap().to_string();
        let members_section = &out[out.find("fn schema_members").unwrap()..];
        let cpu_pos = members_section.find("\"Cpu\"").unwrap();
        let history_pos = members_section.find("\"History\"").unwrap();
        let tags_pos = members_section.find("\"Tags\"").unwrap();
        let blob_pos = members_section.find("\"Blob\"").unwrap();
        let opt_nums_pos = members_section.find("\"OptNums\"").unwrap();
        let std_opt_vec_pos = members_section.find("\"StdOptVec\"").unwrap();
        let custom_vec_pos = members_section.find("\"CustomVec\"").unwrap();

        assert!(members_section[cpu_pos..history_pos].contains("is_many : false"), "{members_section}");
        assert!(members_section[history_pos..tags_pos].contains("is_many : true"), "{members_section}");
        assert!(members_section[tags_pos..blob_pos].contains("is_many : true"), "{members_section}");
        assert!(members_section[blob_pos..opt_nums_pos].contains("is_many : false"), "{members_section}");
        assert!(members_section[opt_nums_pos..std_opt_vec_pos].contains("is_many : true"), "{members_section}");
        assert!(members_section[std_opt_vec_pos..custom_vec_pos].contains("is_many : true"), "{members_section}");
        assert!(members_section[custom_vec_pos..].contains("is_many : false"), "{members_section}");
    }
}

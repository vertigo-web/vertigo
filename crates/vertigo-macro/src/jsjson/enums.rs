use darling::FromAttributes;
use proc_macro::TokenStream;
use proc_macro2::Span;
use quote::quote;
use std::error::Error;
use syn::{DataEnum, Fields, Ident, LitByteStr, ext::IdentExt};

use crate::jsjson::{
    attributes::{ContainerOpts, FieldOpts},
    is_vec_u8, js_json_object, object_ident,
};

// {
//   "Somestring": "foobar"
// }
//
// {
//   "Point": { "x": 10, "y": "one" }
// }
//
// {
//   "Tuple": ["two", 20]
// }
//
// "Nothing"
pub(super) fn impl_js_json_enum(
    name: &Ident,
    data: &DataEnum,
    container_opts: ContainerOpts,
) -> Result<TokenStream, Box<dyn Error>> {
    let object = object_ident();

    // Encoding code for every variant
    let mut variant_encodes = vec![];

    // Names and decoding code of the simple variants (data-less)
    let mut simple_names = vec![];
    let mut simple_decodes = vec![];

    // Names and decoding code of the compound variants (with data)
    let mut compound_names = vec![];
    let mut compound_decodes = vec![];

    for variant in &data.variants {
        let field_opts = FieldOpts::from_attributes(&variant.attrs)?;
        let variant_ident = &variant.ident;
        let variant_name = variant.ident.unraw().to_string();

        let json_key = match field_opts.rename {
            Some(json_key) => json_key,
            None => match container_opts.rename_all {
                Some(rule) => rule.rename(&variant_name),
                None => variant_name.clone(),
            },
        };

        match &variant.fields {
            // Simple variant
            // Enum::Variant <-> "Variant"
            Fields::Unit => {
                variant_encodes.push(quote! { Self::#variant_ident => #json_key.to_json(), });
                simple_names.push(json_key);
                simple_decodes.push(quote! { Ok(Self::#variant_ident), });
            }

            // Compound variant with unnamed field(s) (tuple)
            // Enum::Variant(...) <-> "Variant": ...
            Fields::Unnamed(fields) => {
                // Enum::Variant(T) <-> "Variant": T
                if fields.unnamed.len() == 1 {
                    // Encode
                    let encoded = js_json_object(&[quote! {
                        vertigo::object_insert(&mut #object, #json_key, value.to_json());
                    }]);

                    variant_encodes.push(quote! {
                        Self::#variant_ident(value) => #encoded,
                    });

                    // Decode
                    compound_decodes.push(quote! {
                        vertigo::JsJsonDeserialize::from_json(ctx, value).map(Self::#variant_ident),
                    });

                // Enum::Variant(T1, T2...) <-> "Variant": [T1, T2, ...]
                } else {
                    // Encode
                    let (field_idents, field_encodes) =
                        super::tuple_fields::get_encodes(fields.unnamed.iter());

                    let encoded = js_json_object(&[quote! {
                        vertigo::object_insert(
                            &mut #object,
                            #json_key,
                            vertigo::JsJson::List(::std::vec![#(#field_encodes)*]),
                        );
                    }]);

                    variant_encodes.push(quote! {
                        Self::#variant_ident(#(#field_idents,)*) => #encoded,
                    });

                    // Decode
                    let fields_number = field_idents.len();
                    let field_decodes = super::tuple_fields::get_decodes(field_idents);

                    compound_decodes.push(quote! {
                        match value {
                            vertigo::JsJson::List(fields) => {
                                if fields.len() != #fields_number {
                                    return Err(ctx.add(
                                        format!("Wrong number of fields in tuple for variant {}. Expected {}, got {}", #variant_name, #fields_number, fields.len())
                                    ));
                                }
                                let mut fields_rev = fields.into_iter().rev().collect::<Vec<_>>();
                                Ok(Self::#variant_ident (
                                    #(#field_decodes)*
                                ))
                            },
                            x => Err(ctx.add(
                                format!("Invalid type {} while decoding enum tuple, expected list", x.typename())
                            )),
                        },
                    });
                }

                compound_names.push(json_key);
            }

            // Compound variant with named field(s) (anonymous struct)
            // Enum::Variant { x: X, y: Y, ...) <-> "Variant": { x: X, y: Y, ... }
            Fields::Named(fields) => {
                // Encode
                let field_idents = fields
                    .named
                    .iter()
                    .filter_map(|field| field.ident.clone())
                    .collect::<Vec<_>>();

                let mut field_encodes = fields
                    .named
                    .iter()
                    .filter_map(|field| Some((field.ident.clone()?, &field.ty)))
                    .map(|(field_ident, field_ty)| {
                        let field_name = field_ident.unraw().to_string();

                        // Same treatment a struct field of this type gets - see `is_vec_u8`.
                        let insert = if is_vec_u8(field_ty) {
                            quote! {
                                vertigo::object_insert(&mut #object, #field_name, vertigo::JsJson::Vec(#field_ident));
                            }
                        } else {
                            quote! {
                                vertigo::object_insert(&mut #object, #field_name, #field_ident.to_json());
                            }
                        };

                        (field_name, insert)
                    })
                    .collect::<Vec<_>>();

                // Ascending key order, for the same reason the struct encoder sorts: an
                // insert that lands past everything already in the map shifts nothing.
                field_encodes.sort_by(|(left, _), (right, _)| left.cmp(right));
                let field_encodes = field_encodes
                    .into_iter()
                    .map(|(_, tokens)| tokens)
                    .collect::<Vec<_>>();

                let inner = js_json_object(&field_encodes);
                let encoded = js_json_object(&[quote! {
                    vertigo::object_insert(&mut #object, #json_key, #inner);
                }]);

                variant_encodes.push(quote! {
                    Self::#variant_ident {#(#field_idents,)*} => #encoded,
                });

                // Decode
                let field_decodes = fields
                    .named
                    .iter()
                    .filter_map(|field| Some((field.ident.clone()?, &field.ty)))
                    .map(|(field_ident, field_ty)| {
                        let field_name = field_ident.unraw().to_string();

                        if is_vec_u8(field_ty) {
                            return quote! {
                                #field_ident: value.get_property_bytes(&ctx, #field_name)?,
                            };
                        }

                        quote! {
                            #field_ident: value.get_property(&ctx, #field_name)?,
                        }
                    })
                    .collect::<Vec<_>>();

                compound_decodes.push(quote! {
                    Ok(Self::#variant_ident {
                        #(#field_decodes)*
                    }),
                });
                compound_names.push(json_key);
            }
        }
    }

    let simple = names_in_one(&simple_names)?;
    let simple_len = simple_names.len();
    let compound = names_in_one(&compound_names)?;

    // By the number that `read_variant` gives each variant: the simple ones first
    let decodes = simple_decodes.iter().chain(&compound_decodes);
    let indexes = 0_usize..;

    let result = quote! {
        impl vertigo::JsJsonSerialize for #name {
            fn to_json(self) -> vertigo::JsJson {
                match self {
                    #(#variant_encodes)*
                }
            }
        }

        impl vertigo::JsJsonDeserialize for #name {
            fn from_json(
                ctx: vertigo::JsJsonContext,
                json: vertigo::JsJson,
            ) -> Result<Self, vertigo::JsJsonContext> {
                let (index, mut value) =
                    vertigo::read_variant(&ctx, json, #simple, #simple_len, #compound)?;

                match index {
                    #(#indexes => #decodes)*
                    // `read_variant` gives only the numbers of the names it got
                    _ => Err(ctx),
                }
            }
        }
    };

    Ok(result.into())
}

/// The names of variants as `vertigo::read_variant` takes them: in one byte string, each after
/// a byte with its length.
fn names_in_one(names: &[String]) -> Result<LitByteStr, Box<dyn Error>> {
    let mut bytes = vec![];
    for name in names {
        let length = u8::try_from(name.len())
            .map_err(|_| format!("A variant's name can't be longer than 255 bytes: {name}"))?;
        bytes.push(length);
        bytes.extend(name.bytes());
    }
    Ok(LitByteStr::new(&bytes, Span::call_site()))
}

#[cfg(test)]
mod tests {
    use std::error::Error;

    use super::names_in_one;

    #[test]
    fn each_name_comes_after_its_length_in_bytes() -> Result<(), Box<dyn Error>> {
        let names = ["circle", "", "żółty"].map(String::from);
        assert_eq!(
            names_in_one(&names)?.value(),
            "\x06circle\0\x08żółty".as_bytes()
        );
        assert_eq!(names_in_one(&[])?.value(), b"");
        Ok(())
    }

    #[test]
    fn a_name_too_long_for_a_byte_is_an_error() {
        assert!(names_in_one(&["a".repeat(255)]).is_ok());
        assert!(names_in_one(&["a".repeat(256)]).is_err());
    }
}

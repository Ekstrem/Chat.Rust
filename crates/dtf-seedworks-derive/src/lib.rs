//! Compile-time implementations for DigiTFactory domain markers.
//!
//! The derives deliberately replace .NET reflection: value-object enumeration and
//! bounded-context metadata are generated while compiling the domain crate.

use proc_macro::TokenStream;
use quote::quote;
use syn::{
    parse_macro_input, parse_quote, Data, DeriveInput, Expr, ExprLit, Fields, Lit, Meta, Path,
};

#[proc_macro_derive(BoundedContext, attributes(bounded_context))]
pub fn derive_bounded_context(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match bounded_context_impl(&input) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

#[proc_macro_derive(ValueObject, attributes(value_object))]
pub fn derive_value_object(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    value_object_impl(&input).into()
}

#[proc_macro_derive(AnemicModel, attributes(bounded_context, anemic_model, vo))]
pub fn derive_anemic_model(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match anemic_model_impl(&input) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

#[proc_macro_derive(AggregateRoot, attributes(bounded_context))]
pub fn derive_aggregate_root(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match marker_impl(&input, MarkerKind::AggregateRoot) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

#[proc_macro_derive(ReadModel, attributes(bounded_context))]
pub fn derive_read_model(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match marker_impl(&input, MarkerKind::ReadModel) {
        Ok(tokens) => tokens.into(),
        Err(error) => error.to_compile_error().into(),
    }
}

fn bounded_context_impl(input: &DeriveInput) -> syn::Result<proc_macro2::TokenStream> {
    let mut name = None;
    let mut version = None;

    for attr in &input.attrs {
        if !attr.path().is_ident("bounded_context") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("name") {
                let value = meta.value()?;
                let literal: syn::LitStr = value.parse()?;
                name = Some(literal.value());
                return Ok(());
            }
            if meta.path.is_ident("version") {
                let value = meta.value()?;
                let literal: syn::LitInt = value.parse()?;
                version = Some(literal.base10_parse::<i32>()?);
                return Ok(());
            }
            Err(meta.error("expected `name = \"...\"` or `version = 1`"))
        })?;
    }

    let context_name = name.ok_or_else(|| {
        syn::Error::new_spanned(
            input,
            "missing #[bounded_context(name = \"...\", version = 1)]",
        )
    })?;
    let microservice_version = version
        .ok_or_else(|| syn::Error::new_spanned(input, "missing bounded-context `version`"))?;
    let ident = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();

    Ok(quote! {
        impl #impl_generics ::dtf_seedworks::BoundedContext for #ident #ty_generics #where_clause {
            fn description() -> ::dtf_seedworks::BoundedContextDescription {
                ::dtf_seedworks::BoundedContextDescription {
                    context_name: #context_name,
                    microservice_version: #microservice_version,
                }
            }
        }
    })
}

fn value_object_impl(input: &DeriveInput) -> proc_macro2::TokenStream {
    let ident = &input.ident;
    let mut generics = input.generics.clone();
    generics.make_where_clause().predicates.push(
        parse_quote!(Self: Clone + ::dtf_seedworks::serde::Serialize + Send + Sync + 'static),
    );
    let (impl_generics, ty_generics, where_clause) = generics.split_for_impl();

    quote! {
        impl #impl_generics ::dtf_seedworks::ValueObject for #ident #ty_generics #where_clause {
            fn as_any(&self) -> &dyn ::std::any::Any {
                self
            }

            fn into_any(self: ::std::boxed::Box<Self>) -> ::std::boxed::Box<dyn ::std::any::Any> {
                self
            }

            fn clone_box(&self) -> ::std::boxed::Box<dyn ::dtf_seedworks::ValueObject> {
                ::std::boxed::Box::new(self.clone())
            }

            fn json_payload(
                &self,
            ) -> ::std::result::Result<
                ::dtf_seedworks::serde_json::Value,
                ::dtf_seedworks::SerializationError,
            > {
                ::dtf_seedworks::serde_json::to_value(self).map_err(|error| {
                    ::dtf_seedworks::SerializationError::Serialize(error.to_string())
                })
            }

            fn type_name(&self) -> &'static str {
                ::std::any::type_name::<Self>()
            }
        }
    }
}

fn anemic_model_impl(input: &DeriveInput) -> syn::Result<proc_macro2::TokenStream> {
    let context = parse_context(input)?;
    let mut empty_field = None;
    for attr in &input.attrs {
        if !attr.path().is_ident("anemic_model") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("empty") {
                let literal: syn::LitStr = meta.value()?.parse()?;
                empty_field = Some(syn::Ident::new(&literal.value(), literal.span()));
                Ok(())
            } else {
                Err(meta.error("expected `empty = \"field_name\"`"))
            }
        })?;
    }
    let ident = &input.ident;
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new_spanned(
            input,
            "AnemicModel can only be derived for a struct",
        ));
    };
    let Fields::Named(fields) = &data.fields else {
        return Err(syn::Error::new_spanned(
            input,
            "AnemicModel requires named fields",
        ));
    };

    let mut value_objects = Vec::new();
    for field in &fields.named {
        let field_ident = field.ident.as_ref().expect("named field");
        let mut key = None;
        let mut is_vo = false;
        for attr in &field.attrs {
            if !attr.path().is_ident("vo") {
                continue;
            }
            is_vo = true;
            match &attr.meta {
                Meta::Path(_) => {}
                Meta::List(_) => attr.parse_nested_meta(|meta| {
                    if meta.path.is_ident("key") {
                        let literal: syn::LitStr = meta.value()?.parse()?;
                        key = Some(literal.value());
                        Ok(())
                    } else {
                        Err(meta.error("expected `key = \"...\"`"))
                    }
                })?,
                Meta::NameValue(_) => {
                    return Err(syn::Error::new_spanned(
                        attr,
                        "use #[vo] or #[vo(key = \"...\")]",
                    ));
                }
            }
        }
        if is_vo {
            value_objects.push((key.unwrap_or_else(|| field_ident.to_string()), field_ident));
        }
    }

    let insertions = value_objects.iter().map(|(key, field)| {
        quote! {
            result.insert(
                #key.to_owned(),
                ::std::boxed::Box::new(self.#field.clone())
                    as ::std::boxed::Box<dyn ::dtf_seedworks::ValueObject>,
            );
        }
    });
    let empty_guard = empty_field.map(|field| {
        quote! {
            if self.#field {
                return result;
            }
        }
    });
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();

    Ok(quote! {
        impl #impl_generics ::dtf_seedworks::AnemicModel<#context> for #ident #ty_generics #where_clause {
            fn id(&self) -> ::dtf_seedworks::uuid::Uuid {
                self.id
            }

            fn version(&self) -> i64 {
                self.version
            }

            fn correlation_token(&self) -> ::dtf_seedworks::uuid::Uuid {
                self.correlation_token
            }

            fn command_name(&self) -> &str {
                &self.command_name
            }

            fn subject_name(&self) -> &str {
                &self.subject_name
            }

            fn value_objects(
                &self,
            ) -> ::std::collections::HashMap<
                ::std::string::String,
                ::std::boxed::Box<dyn ::dtf_seedworks::ValueObject>,
            > {
                let mut result = ::std::collections::HashMap::new();
                #empty_guard
                #(#insertions)*
                result
            }
        }
    })
}

enum MarkerKind {
    AggregateRoot,
    ReadModel,
}

fn marker_impl(input: &DeriveInput, kind: MarkerKind) -> syn::Result<proc_macro2::TokenStream> {
    let context = parse_context(input)?;
    let ident = &input.ident;
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    let marker = match kind {
        MarkerKind::AggregateRoot => quote!(::dtf_seedworks::AggregateRoot),
        MarkerKind::ReadModel => quote!(::dtf_seedworks::ReadModel),
    };
    Ok(quote! {
        impl #impl_generics #marker<#context> for #ident #ty_generics #where_clause {}
    })
}

fn parse_context(input: &DeriveInput) -> syn::Result<Path> {
    for attr in &input.attrs {
        if !attr.path().is_ident("bounded_context") {
            continue;
        }
        if let Meta::NameValue(name_value) = &attr.meta {
            if let Expr::Lit(ExprLit {
                lit: Lit::Str(value),
                ..
            }) = &name_value.value
            {
                return syn::parse_str::<Path>(&value.value());
            }
        }
        return Err(syn::Error::new_spanned(
            attr,
            "use #[bounded_context = \"path::ToContext\"]",
        ));
    }
    Err(syn::Error::new_spanned(
        input,
        "missing #[bounded_context = \"path::ToContext\"]",
    ))
}

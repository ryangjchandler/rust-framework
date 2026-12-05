//! `#[derive(Inertia)]`: a struct of page props that a handler returns as its page, or, with
//! `#[inertia(shared)]`, the props that `HandleInertiaRequests::share` returns.

use proc_macro2::TokenStream;
use quote::quote;
use syn::{Data, DeriveInput, Fields, LitStr};

/// What `#[inertia(..)]` says: the page component, or that the props are shared.
enum Kind {
    Page(LitStr),
    Shared,
}

fn kind(input: &DeriveInput) -> syn::Result<Kind> {
    let mut kind = None;
    for attr in input.attrs.iter().filter(|attr| attr.path().is_ident("inertia")) {
        if kind.is_some() {
            return Err(syn::Error::new_spanned(attr, "duplicate `#[inertia(..)]` attribute"));
        }
        kind = Some(attr.parse_args_with(|input: syn::parse::ParseStream| {
            if input.peek(LitStr) {
                let component: LitStr = input.parse()?;
                if component.value().is_empty() {
                    return Err(syn::Error::new_spanned(
                        component,
                        "name the page component, such as \"Posts/Show\"",
                    ));
                }
                return Ok(Kind::Page(component));
            }
            let ident: syn::Ident = input.parse()?;
            if ident == "shared" && input.is_empty() {
                Ok(Kind::Shared)
            } else {
                Err(syn::Error::new_spanned(ident, USAGE))
            }
        })?);
    }
    kind.ok_or_else(|| syn::Error::new_spanned(&input.ident, USAGE))
}

const USAGE: &str =
    "name the page component with `#[inertia(\"Posts/Show\")]`, or mark shared props with `#[inertia(shared)]`";

pub(crate) fn expand(input: DeriveInput) -> syn::Result<TokenStream> {
    let name = &input.ident;
    if !matches!(&input.data, Data::Struct(data) if matches!(data.fields, Fields::Named(_))) {
        return Err(syn::Error::new_spanned(
            name,
            "`Inertia` goes on a struct with named fields, one for each prop",
        ));
    }
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(&input.generics, "page props can't be generic"));
    }
    let describe = quote! {
        |__types| {
            #[allow(unused_imports)]
            use ::laravel::wayfinder::__private::{Typed as _, Untyped as _};
            (&::laravel::wayfinder::__private::Probe::<#name>::new()).__typescript(__types)
        }
    };

    Ok(match kind(&input)? {
        Kind::Page(component) => quote! {
            impl #name {
                /// The page component that renders these props.
                pub const COMPONENT: &'static str = #component;
            }

            impl ::laravel::inertia::__Component for #name {
                const __COMPONENT: &'static str = #component;
            }

            impl ::core::convert::From<#name> for ::laravel::inertia::Page {
                #[track_caller]
                fn from(props: #name) -> Self {
                    ::laravel::inertia::__render(#component, props)
                }
            }

            impl ::laravel::http::IntoResponse for #name {
                #[track_caller]
                fn into_response(self) -> ::laravel::http::Response {
                    ::laravel::http::IntoResponse::into_response(::laravel::inertia::Page::from(self))
                }
            }

            ::laravel::__wayfinder! {
                ::laravel::__inventory::submit! {
                    ::laravel::wayfinder::__Page {
                        component: #component,
                        describe: #describe,
                        returned_as: |__name| {
                            __name == ::core::any::type_name::<#name>()
                                || __name == ::core::any::type_name::<::laravel::Result<#name>>()
                        },
                    }
                }
            }
        },
        Kind::Shared => quote! {
            impl ::core::convert::From<#name> for ::laravel::inertia::Props {
                fn from(props: #name) -> Self {
                    ::laravel::inertia::__shared(props)
                }
            }

            ::laravel::__wayfinder! {
                ::laravel::__inventory::submit! {
                    ::laravel::wayfinder::__Shared { describe: #describe }
                }
            }
        },
    })
}

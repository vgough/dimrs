//! Naming conventions for `#[mvar]`-generated symbols.

#![allow(dead_code)]

use proc_macro2::Ident;
use quote::format_ident;
use syn::Ident as SynIdent;

/// Hidden module name for an annotated function: `__mvar_{fn_ident}`.
pub fn fn_module_ident(fn_ident: &SynIdent) -> Ident {
    format_ident!("__mvar_{}", fn_ident)
}

/// Hidden module name for a `#[mvar_generator]` registration hook:
/// `__mvar_gen_{fn_ident}`.
pub fn generator_module_ident(fn_ident: &SynIdent) -> Ident {
    format_ident!("__mvar_gen_{}", fn_ident)
}

/// Method name used to obtain a generator's `PCollection` producer:
/// `{generator}::produce`.
pub fn generator_produce_method() -> Ident {
    format_ident!("produce")
}

/// Rewrites the callee path of a dimensional binding (e.g. `range` or
/// `mylib::range`) to call its generator's producer method
/// (`range::produce` or `mylib::range::produce`).
pub fn producer_path(callee: &syn::Path) -> syn::Path {
    let mut path = callee.clone();
    path.segments.push(syn::PathSegment {
        ident: generator_produce_method(),
        arguments: syn::PathArguments::None,
    });
    path
}

/// Registry key for a generator: `{module_path}::{fn_ident}`.
pub fn generator_registry_key_tokens(fn_ident: &SynIdent) -> proc_macro2::TokenStream {
    quote::quote! { concat!(module_path!(), "::", stringify!(#fn_ident)) }
}

/// Pipeline entry point inside the hidden module.
pub fn mvar_impl_ident() -> Ident {
    format_ident!("mvar_impl")
}

/// Role of a per-binding generated producer symbol.
pub enum ProducerRole {
    Adapter,
    GroupReduce,
    GroupReduceKey,
    GroupReducePair,
}

impl ProducerRole {
    fn suffix(self) -> &'static str {
        match self {
            Self::Adapter => "adapter",
            Self::GroupReduce => "group_reduce",
            Self::GroupReduceKey => "group_reduce_key",
            Self::GroupReducePair => "group_reduce_pair",
        }
    }
}

/// Producer symbol inside a hidden module: `{var_ident}_{role_suffix}`.
pub fn producer_ident(var_ident: &SynIdent, role: ProducerRole) -> Ident {
    format_ident!("{}_{}", var_ident, role.suffix())
}

/// Fully-qualified name for an entry / `#[mvar]` function:
/// `{module_path}::{fn_ident}`. Used for `MvarCtx::enter_function`, not a
/// link-time registry.
pub fn function_name_tokens(fn_ident: &SynIdent) -> proc_macro2::TokenStream {
    quote::quote! { concat!(module_path!(), "::", stringify!(#fn_ident)) }
}

/// Registry key for a producer: `{module_path}::__mvar_{fn}::{producer}`.
pub fn producer_registry_key_tokens(
    fn_ident: &SynIdent,
    producer: &Ident,
) -> proc_macro2::TokenStream {
    let module = fn_module_ident(fn_ident);
    quote::quote! {
        concat!(
            module_path!(),
            "::",
            stringify!(#module),
            "::",
            stringify!(#producer)
        )
    }
}

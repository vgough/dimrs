use crate::naming::{generator_module_ident, generator_produce_method, generator_registry_key_tokens};
use crate::synthesize::compile_error;
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{FnArg, GenericArgument, Ident, ItemFn, Pat, PathArguments, ReturnType, Type};

/// Expands a `#[mvar_generator]` producer function.
///
/// The annotated function must take `&MvarCtx` as its first parameter and
/// return `PCollection<T>`. It is split into two public items sharing the
/// function's name (Rust keeps the value and type namespaces separate):
///
/// - a scalar **surface** function (same signature, but returning `T`) used
///   to type-check call sites when the enclosing `#[mvar]` body is *not*
///   macro-expanded (e.g. when called directly, outside a pipeline);
/// - an uninhabited **producer** carrier (an empty `enum` of the same name)
///   whose `produce` associated function is the original body, returning
///   `PCollection<T>`. `#[mvar]` synthesis calls this when building the
///   equivalent pipeline.
///
/// Both are registered in [`mvar::registry`] under `{module_path}::{name}`
/// so [`bind!`](crate::bind) and friends can validate linkage.
pub fn expand_generator(input: ItemFn) -> TokenStream {
    match try_expand_generator(input) {
        Ok(tokens) => tokens,
        Err(message) => compile_error(&message),
    }
}

fn try_expand_generator(input: ItemFn) -> Result<TokenStream, String> {
    let fn_ident = input.sig.ident.clone();
    let fn_vis = input.vis.clone();
    let fn_attrs = input.attrs.clone();
    let orig_block = input.block.clone();

    check_ctx_param(&input.sig)?;
    let ctx_ident = ctx_param_ident(&input.sig)?;
    let elem_ty = extract_pcollection_elem(&input.sig.output)?;
    let call_args = forward_args(&input.sig)?;

    let produce_ident = generator_produce_method();
    let module_ident = generator_module_ident(&fn_ident);
    let name_const = format_ident!("__MVAR_GENERATOR_NAME_{}", fn_ident);
    let registry_key = generator_registry_key_tokens(&fn_ident);

    let mut surface_sig = input.sig.clone();
    surface_sig.output = ReturnType::Type(Default::default(), Box::new(elem_ty));

    let mut produce_sig = input.sig.clone();
    produce_sig.ident = produce_ident;

    Ok(quote! {
        #[allow(dead_code)]
        #(#fn_attrs)*
        #fn_vis #surface_sig {
            let _ = &*#module_ident::ENSURE_REGISTERED;
            let __coll = #fn_ident::produce(#(#call_args),*);
            ::mvar::MvarCtx::collect(#ctx_ident, __coll)
                .expect("mvar generator failed")
                .into_iter()
                .next()
                .expect("mvar generator produced no elements")
        }

        // An empty enum (rather than a unit struct) is used as the producer
        // carrier: unit structs occupy both the type *and* value namespaces
        // (their "value" is the unit instance), which would collide with the
        // surface function above. Empty enums are type-namespace only and
        // are the idiomatic Rust way to create an uninhabited, instance-free
        // namespace for associated functions.
        #[doc(hidden)]
        #[allow(non_camel_case_types)]
        #fn_vis enum #fn_ident {}

        impl #fn_ident {
            #(#fn_attrs)*
            #fn_vis #produce_sig {
                let _ = &*#module_ident::ENSURE_REGISTERED;
                #orig_block
            }
        }

        #[doc(hidden)]
        #[allow(non_snake_case, non_upper_case_globals)]
        const #name_const: &str = #registry_key;

        #[doc(hidden)]
        #[allow(non_snake_case, unused)]
        mod #module_ident {
            use super::*;

            pub static ENSURE_REGISTERED: ::std::sync::LazyLock<()> =
                ::std::sync::LazyLock::new(|| {
                    ::mvar::registry::register_producer(::mvar::registry::ProducerEntry {
                        name: #name_const,
                    });
                });
        }
    })
}

fn check_ctx_param(sig: &syn::Signature) -> Result<(), String> {
    let first = sig
        .inputs
        .first()
        .ok_or_else(|| "mvar generator must have at least one parameter".to_string())?;

    let FnArg::Typed(pat_type) = first else {
        return Err("mvar generator must take &MvarCtx as its first parameter, not self".to_string());
    };

    let Type::Reference(type_ref) = pat_type.ty.as_ref() else {
        return Err("mvar generator's first parameter must be &MvarCtx".to_string());
    };

    let Type::Path(type_path) = type_ref.elem.as_ref() else {
        return Err("mvar generator's first parameter must be &MvarCtx".to_string());
    };

    let is_ctx = type_path
        .path
        .segments
        .last()
        .is_some_and(|seg| seg.ident == "MvarCtx");
    if !is_ctx {
        return Err("mvar generator's first parameter must be &MvarCtx".to_string());
    }

    match pat_type.pat.as_ref() {
        Pat::Ident(_) => Ok(()),
        _ => Err("mvar generator ctx parameter must be a simple identifier".to_string()),
    }
}

fn ctx_param_ident(sig: &syn::Signature) -> Result<Ident, String> {
    let first = sig
        .inputs
        .first()
        .ok_or_else(|| "mvar generator must have at least one parameter".to_string())?;

    let FnArg::Typed(pat_type) = first else {
        return Err("mvar generator must take &MvarCtx as its first parameter, not self".to_string());
    };

    match pat_type.pat.as_ref() {
        Pat::Ident(pat) => Ok(pat.ident.clone()),
        _ => Err("mvar generator ctx parameter must be a simple identifier".to_string()),
    }
}

fn extract_pcollection_elem(output: &ReturnType) -> Result<Type, String> {
    let ReturnType::Type(_, ty) = output else {
        return Err("mvar generator must return PCollection<T>".to_string());
    };

    let Type::Path(type_path) = ty.as_ref() else {
        return Err("mvar generator must return PCollection<T>".to_string());
    };

    let Some(seg) = type_path.path.segments.last() else {
        return Err("mvar generator must return PCollection<T>".to_string());
    };

    if seg.ident != "PCollection" {
        return Err("mvar generator must return PCollection<T>".to_string());
    }

    let PathArguments::AngleBracketed(args) = &seg.arguments else {
        return Err("PCollection<T> requires exactly one type argument".to_string());
    };

    let mut type_args = args.args.iter().filter_map(|arg| match arg {
        GenericArgument::Type(ty) => Some(ty.clone()),
        _ => None,
    });

    let elem = type_args
        .next()
        .ok_or_else(|| "PCollection<T> requires exactly one type argument".to_string())?;

    if type_args.next().is_some() {
        return Err("PCollection<T> requires exactly one type argument".to_string());
    }

    Ok(elem)
}

fn forward_args(sig: &syn::Signature) -> Result<Vec<Ident>, String> {
    sig.inputs
        .iter()
        .map(|arg| match arg {
            FnArg::Typed(pat_type) => match pat_type.pat.as_ref() {
                Pat::Ident(pat) => Ok(pat.ident.clone()),
                _ => Err("mvar generator parameters must be simple identifiers".to_string()),
            },
            FnArg::Receiver(_) => Err("mvar generator must not take self".to_string()),
        })
        .collect()
}

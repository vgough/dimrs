use crate::analyze::analyze;
use crate::naming::{fn_module_ident, function_name_tokens, mvar_impl_ident};
use crate::synthesize::{compile_error, synthesize};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{FnArg, GenericArgument, Ident, ItemFn, Pat, PathArguments, ReturnType, Type};

/// Expands a `#[mvar_entry]` function into a pipeline entry point.
///
/// Unlike [`super::expand_mvar`], the public function itself begins the Ironbeam
/// pipeline (via `enter_function`) and runs it before returning. Callers invoke
/// the annotated function directly — `bind!` is optional.
///
/// Entry functions must take `&MvarCtx` first, return `Result<T, E>` (pipeline
/// failures are propagated with `?`), and must not accept or return
/// `PCollection<_>` (dimensional) values.
pub fn expand_entry(input: ItemFn) -> TokenStream {
    match try_expand_entry(input) {
        Ok(tokens) => tokens,
        Err(message) => compile_error(&message),
    }
}

fn try_expand_entry(input: ItemFn) -> Result<TokenStream, String> {
    check_ctx_param(&input.sig)?;
    check_result_return(&input.sig)?;
    check_no_dimensional_io(&input.sig)?;

    let fn_ident = &input.sig.ident;
    let fn_vis = &input.vis;
    let fn_attrs = &input.attrs;
    let fn_sig = &input.sig;
    let fn_block = &input.block;

    let impl_body = match analyze(&input) {
        Ok(program) => synthesize(&input, &program, true),
        Err(message) => compile_error(&message),
    };

    let call_args = forward_args(&input.sig)?;
    let module_ident = fn_module_ident(fn_ident);
    let name_const = format_ident!("__MVAR_NAME_{}", fn_ident);
    let impl_ident = mvar_impl_ident();
    let typecheck_ident = format_ident!("__mvar_typecheck_{}", fn_ident);
    let name_tokens = function_name_tokens(fn_ident);

    let mut impl_sig = input.sig.clone();
    impl_sig.ident = impl_ident.clone();

    let mut typecheck_sig = input.sig.clone();
    typecheck_sig.ident = typecheck_ident;

    Ok(quote! {
        #(#fn_attrs)*
        #fn_vis #fn_sig {
            #module_ident::#impl_ident(#(#call_args),*)
        }

        // Retained so the author's sequential body still type-checks; never
        // called at runtime (the public function above runs the pipeline).
        #[allow(dead_code)]
        #typecheck_sig #fn_block

        #[doc(hidden)]
        #[allow(non_snake_case, non_upper_case_globals)]
        const #name_const: &str = #name_tokens;

        #[doc(hidden)]
        #[allow(non_snake_case, unused)]
        mod #module_ident {
            use super::*;

            pub const NAME: &str = #name_const;

            pub #impl_sig {
                ::mvar::MvarCtx::enter_function(ctx, NAME);
                #impl_body
            }
        }
    })
}

fn check_ctx_param(sig: &syn::Signature) -> Result<(), String> {
    let first = sig
        .inputs
        .first()
        .ok_or_else(|| "mvar entry must have at least one parameter".to_string())?;

    let FnArg::Typed(pat_type) = first else {
        return Err("mvar entry must take &MvarCtx as its first parameter, not self".to_string());
    };

    let Type::Reference(type_ref) = pat_type.ty.as_ref() else {
        return Err("mvar entry's first parameter must be &MvarCtx".to_string());
    };

    let Type::Path(type_path) = type_ref.elem.as_ref() else {
        return Err("mvar entry's first parameter must be &MvarCtx".to_string());
    };

    let is_ctx = type_path
        .path
        .segments
        .last()
        .is_some_and(|seg| seg.ident == "MvarCtx");
    if !is_ctx {
        return Err("mvar entry's first parameter must be &MvarCtx".to_string());
    }

    match pat_type.pat.as_ref() {
        Pat::Ident(_) => Ok(()),
        _ => Err("mvar entry ctx parameter must be a simple identifier".to_string()),
    }
}

fn check_result_return(sig: &syn::Signature) -> Result<(), String> {
    let ReturnType::Type(_, ty) = &sig.output else {
        return Err(
            "mvar entry must return Result<T, E> (pipeline execution can fail)".to_string(),
        );
    };

    if !type_is_result(ty.as_ref()) {
        return Err(
            "mvar entry must return Result<T, E> (pipeline execution can fail)".to_string(),
        );
    }

    Ok(())
}

fn type_is_result(ty: &Type) -> bool {
    let Type::Path(type_path) = ty else {
        return false;
    };
    type_path
        .path
        .segments
        .last()
        .is_some_and(|seg| seg.ident == "Result")
}

fn check_no_dimensional_io(sig: &syn::Signature) -> Result<(), String> {
    for arg in &sig.inputs {
        let FnArg::Typed(pat_type) = arg else {
            continue;
        };
        if type_contains_pcollection(pat_type.ty.as_ref()) {
            return Err(
                "mvar entry cannot take dimensional inputs (PCollection<_>); \
                 use a generator or an inner #[mvar] function instead"
                    .to_string(),
            );
        }
    }

    if let ReturnType::Type(_, ty) = &sig.output {
        // Result<PCollection<_>, _> is still dimensional output.
        if let Type::Path(type_path) = ty.as_ref() {
            if let Some(seg) = type_path.path.segments.last() {
                if seg.ident == "Result" {
                    if let PathArguments::AngleBracketed(args) = &seg.arguments {
                        if let Some(GenericArgument::Type(ok_ty)) = args.args.first() {
                            if type_contains_pcollection(ok_ty) {
                                return Err(
                                    "mvar entry cannot produce dimensional outputs (PCollection<_>); \
                                     reduce to a scalar before returning"
                                        .to_string(),
                                );
                            }
                        }
                    }
                    return Ok(());
                }
            }
        }
        if type_contains_pcollection(ty.as_ref()) {
            return Err(
                "mvar entry cannot produce dimensional outputs (PCollection<_>); \
                 reduce to a scalar before returning"
                    .to_string(),
            );
        }
    }

    Ok(())
}

fn type_contains_pcollection(ty: &Type) -> bool {
    match ty {
        Type::Path(type_path) => {
            if type_path
                .path
                .segments
                .last()
                .is_some_and(|seg| seg.ident == "PCollection")
            {
                return true;
            }
            type_path.path.segments.iter().any(|seg| match &seg.arguments {
                PathArguments::AngleBracketed(args) => args.args.iter().any(|arg| match arg {
                    GenericArgument::Type(inner) => type_contains_pcollection(inner),
                    _ => false,
                }),
                _ => false,
            })
        }
        Type::Reference(r) => type_contains_pcollection(r.elem.as_ref()),
        Type::Tuple(t) => t.elems.iter().any(type_contains_pcollection),
        Type::Paren(p) => type_contains_pcollection(p.elem.as_ref()),
        Type::Group(g) => type_contains_pcollection(g.elem.as_ref()),
        Type::Slice(s) => type_contains_pcollection(s.elem.as_ref()),
        Type::Array(a) => type_contains_pcollection(a.elem.as_ref()),
        Type::Ptr(p) => type_contains_pcollection(p.elem.as_ref()),
        _ => false,
    }
}

fn forward_args(sig: &syn::Signature) -> Result<Vec<Ident>, String> {
    sig.inputs
        .iter()
        .map(|arg| match arg {
            FnArg::Typed(pat_type) => match pat_type.pat.as_ref() {
                Pat::Ident(pat) => Ok(pat.ident.clone()),
                _ => Err("mvar entry parameters must be simple identifiers".to_string()),
            },
            FnArg::Receiver(_) => Err("mvar entry must not take self".to_string()),
        })
        .collect()
}

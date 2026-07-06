use crate::analyze::analyze;
use crate::naming::{fn_module_ident, function_registry_key_tokens, mvar_impl_ident};
use crate::synthesize::{compile_error, synthesize};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::ItemFn;

pub fn expand_mvar(input: ItemFn) -> TokenStream {
    let fn_ident = &input.sig.ident;
    let fn_vis = &input.vis;
    let fn_attrs = &input.attrs;
    let fn_sig = &input.sig;
    let fn_block = &input.block;

    let impl_body = match analyze(&input) {
        Ok(program) => synthesize(&input, &program),
        Err(message) => compile_error(&message),
    };

    let module_ident = fn_module_ident(fn_ident);
    let name_const = format_ident!("__MVAR_NAME_{}", fn_ident);
    let impl_ident = mvar_impl_ident();
    let registry_key = function_registry_key_tokens(fn_ident);

    let mut impl_sig = input.sig.clone();
    impl_sig.ident = impl_ident;

    quote! {
        #[allow(dead_code)]
        #(#fn_attrs)*
        #fn_vis #fn_sig #fn_block

        #[doc(hidden)]
        #[allow(non_snake_case, non_upper_case_globals)]
        const #name_const: &str = #registry_key;

        #[doc(hidden)]
        #[allow(non_snake_case, unused)]
        mod #module_ident {
            use super::*;

            pub const NAME: &str = #name_const;

            pub static ENSURE_REGISTERED: ::std::sync::LazyLock<()> =
                ::std::sync::LazyLock::new(|| {
                    ::mvar::registry::register_function(::mvar::registry::FunctionEntry {
                        name: NAME,
                    });
                });

            pub #impl_sig {
                let _ = &*ENSURE_REGISTERED;
                ::mvar::MvarCtx::enter_function(ctx, NAME);
                #impl_body
            }
        }
    }
}

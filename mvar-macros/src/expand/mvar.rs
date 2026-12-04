use super::rewrite_typecheck_block;
use crate::analyze::analyze;
use crate::naming::{fn_module_ident, function_name_tokens, mvar_impl_ident};
use crate::synthesize::{compile_error, synthesize, SynthesisMode};
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::ItemFn;

pub fn expand_mvar(input: ItemFn) -> TokenStream {
    let fn_ident = &input.sig.ident;
    let fn_vis = &input.vis;
    let fn_attrs = &input.attrs;
    let fn_sig = &input.sig;

    let (impl_body, typecheck_block) = match analyze(&input) {
        Ok(program) => (
            synthesize(&input, &program, SynthesisMode::Eager),
            rewrite_typecheck_block(&input.block, &program.outer_scopes),
        ),
        Err(message) => (compile_error(&message), syn::parse_quote!({ loop {} })),
    };

    let module_ident = fn_module_ident(fn_ident);
    let name_const = format_ident!("__MVAR_NAME_{}", fn_ident);
    let impl_ident = mvar_impl_ident();
    let name_tokens = function_name_tokens(fn_ident);

    let mut impl_sig = input.sig.clone();
    impl_sig.ident = impl_ident;

    quote! {
        #[allow(dead_code)]
        #(#fn_attrs)*
        #fn_vis #fn_sig #typecheck_block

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
    }
}

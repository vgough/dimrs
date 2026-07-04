use crate::naming::{fn_module_ident, function_registry_key_tokens, mvar_impl_ident};
use proc_macro::TokenStream;
use quote::quote;
use syn::{parse_macro_input, Ident};

pub fn expand_bind(input: TokenStream) -> TokenStream {
    let fn_ident = parse_macro_input!(input as Ident);
    let module_ident = fn_module_ident(&fn_ident);
    let impl_ident = mvar_impl_ident();
    let registry_key = function_registry_key_tokens(&fn_ident);

    TokenStream::from(quote! {
        {
            const __MVAR_BIND_NAME: &str = #registry_key;
            let _ = &*#module_ident::ENSURE_REGISTERED;
            ::mvar::registry::expect_function(__MVAR_BIND_NAME);
            #module_ident::#impl_ident
        }
    })
}

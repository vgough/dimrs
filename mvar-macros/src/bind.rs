use crate::naming::{fn_module_ident, mvar_impl_ident};
use proc_macro::TokenStream;
use quote::quote;
use syn::{parse_macro_input, Ident};

pub fn expand_bind(input: TokenStream) -> TokenStream {
    let fn_ident = parse_macro_input!(input as Ident);
    let module_ident = fn_module_ident(&fn_ident);
    let impl_ident = mvar_impl_ident();

    TokenStream::from(quote! {
        #module_ident::#impl_ident
    })
}

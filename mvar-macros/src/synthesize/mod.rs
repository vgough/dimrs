mod ironbeam;

use crate::analyze::MvarProgram;
use proc_macro2::TokenStream;
use quote::quote;
use syn::ItemFn;

pub fn synthesize(input: &ItemFn, program: &MvarProgram, fallible: bool) -> TokenStream {
    ironbeam::synthesize(program, &input.sig, fallible)
}

pub fn compile_error(message: &str) -> TokenStream {
    let msg = format!("mvar: {message}");
    quote! {
        ::core::compile_error!(#msg);
    }
}

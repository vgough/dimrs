mod ironbeam;

use crate::analyze::MvarProgram;
use proc_macro2::TokenStream;
use quote::quote;
use syn::ItemFn;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SynthesisMode {
    Eager,
    LazyRecipe,
}

pub fn synthesize(input: &ItemFn, program: &MvarProgram, mode: SynthesisMode) -> TokenStream {
    ironbeam::synthesize(program, &input.sig, mode)
}

pub fn compile_error(message: &str) -> TokenStream {
    let msg = format!("mvar: {message}");
    quote! {
        ::core::compile_error!(#msg);
    }
}

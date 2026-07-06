//! Proc macros for the mvar dimensional programming model.
//!
//! - [`mvar`] rewrites an annotated function into an Ironbeam pipeline.
//! - [`mvar_fn`] marks a function as a dimensional constructor callable with
//!   `MvarCtx` as its first argument.
//! - [`bind`] resolves a registered `#[mvar]` function to its generated wrapper.

mod bind;
mod analyze;
mod expand;
mod naming;
mod synthesize;

use proc_macro::TokenStream;
use syn::{parse_macro_input, ItemFn};

use expand::expand_mvar;

/// Rewrites an annotated function into an Ironbeam pipeline graph.
///
/// The function must take `MvarCtx` as its first parameter.
/// `let` bindings whose RHS is a call to a `#[mvar_fn]` with `ctx` as the first
/// argument are treated as dimensional variables.
#[proc_macro_attribute]
pub fn mvar(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as ItemFn);
    TokenStream::from(expand_mvar(input))
}

/// Marks a function as an mvar dimensional constructor.
///
/// Such functions are recognized at call sites inside `#[mvar]` functions when
/// `ctx` is passed as the first argument.
#[proc_macro_attribute]
pub fn mvar_fn(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as ItemFn);
    TokenStream::from(quote::quote! { #input })
}

/// Binds an `#[mvar]` function to its generated pipeline wrapper.
///
/// # Example
///
/// ```ignore
/// let top_word = bind!(top_word);
/// top_word(&ctx, filename)?;
/// ```
#[proc_macro]
pub fn bind(input: TokenStream) -> TokenStream {
    bind::expand_bind(input)
}

//! Proc macros for the mvar dimensional programming model.
//!
//! - [`mvar`] rewrites an annotated function into an Ironbeam pipeline.
//! - [`mvar_fn`] marks a function as a dimensional constructor callable with
//!   `MvarCtx` as its first argument.

use proc_macro::TokenStream;
use syn::{parse_macro_input, ItemFn};

/// Rewrites an annotated function into an Ironbeam pipeline graph.
///
/// The function must take `MvarCtx` as its first parameter.
/// `let` bindings whose RHS is a call to a `#[mvar_fn]` with `ctx` as the first
/// argument are treated as dimensional variables.
///
/// Placeholder: passes the function through unchanged until the synthesis pass
/// is implemented.
#[proc_macro_attribute]
pub fn mvar(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as ItemFn);
    TokenStream::from(quote::quote! { #input })
}

/// Marks a function as an mvar dimensional constructor.
///
/// Such functions are recognized at call sites inside `#[mvar]` functions when
/// `ctx` is passed as the first argument.
///
/// Placeholder: passes the function through unchanged until analysis support
/// is implemented.
#[proc_macro_attribute]
pub fn mvar_fn(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as ItemFn);
    TokenStream::from(quote::quote! { #input })
}

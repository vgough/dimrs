//! Proc macros for the mvar dimensional programming model.
//!
//! Import these macros from the `mvar` crate. Start with [`mvar_entry`] to
//! build a pipeline that returns a lazy `Recipe<T>`. Use [`mvar_generator`]
//! to define a source. For eager execution, use [`mvar`] with [`bind!`].

mod analyze;
mod bind;
mod expand;
mod naming;
mod synthesize;

use proc_macro::TokenStream;
use syn::{parse_macro_input, ItemFn};

use expand::{expand_entry, expand_generator, expand_mvar};

/// Annotates a pipeline **entry** function.
///
/// Take `&MvarCtx` first and declare a return type of `Recipe<T>` or
/// `Recipe<T, E>`. Write the body as if it returned `T`. The inputs and
/// result must be non-dimensional values, excluding `PCollection<_>`.
///
/// Call the function directly to build a fresh pipeline. Accessing the
/// result runs it. The optional [`bind!`] wrapper has the same behavior.
///
/// ```ignore
/// use mvar::{mvar_entry, range, MvarCtx, Recipe};
///
/// #[mvar_entry]
/// fn sum(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<i64> {
///     let i = range(ctx, min, max);
///     #[reduce]
///     let mut total: i64;
///     total += i;
///     total
/// }
///
/// fn main() -> anyhow::Result<()> {
///     let pending = sum(&MvarCtx::new(), 1, 11);
///     assert_eq!(pending.run()?, 55);
///     Ok(())
/// }
/// ```
#[proc_macro_attribute]
pub fn mvar_entry(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as ItemFn);
    TokenStream::from(expand_entry(input))
}

/// Rewrites an annotated function into an Ironbeam pipeline graph.
///
/// Take `&MvarCtx` first and return the result directly. A `let` binding
/// initialized by a generator call with the context first introduces a
/// dimensional variable.
///
/// Call the wrapper selected by [`bind!`] to execute the pipeline eagerly.
/// Calling the function directly runs the scalar body retained for type
/// checking. Use [`mvar_entry`] for a lazy recipe.
#[proc_macro_attribute]
pub fn mvar(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as ItemFn);
    TokenStream::from(expand_mvar(input))
}

/// Marks a function as an mvar dimensional constructor ("generator").
///
/// The annotated function must take `&MvarCtx` as its first parameter and
/// return `PCollection<T>`.
///
/// ```ignore
/// use mvar::{mvar_generator, source, MvarCtx, PCollection};
///
/// #[mvar_generator]
/// fn range(ctx: &MvarCtx, min: i64, max: i64) -> PCollection<i64> {
///     source(ctx, min..max)
/// }
/// ```
///
/// Generated pipelines call `range::produce(...)` to build a `PCollection<i64>`.
/// The scalar function `range(...)` lets Rust type-check the pipeline body.
/// Calling it directly collects the values and returns the first, panicking
/// if collection fails or yields no elements. Both items keep the original
/// visibility.
#[proc_macro_attribute]
pub fn mvar_generator(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as ItemFn);
    TokenStream::from(expand_generator(input))
}

/// Deprecated alias for [`mvar_generator`].
#[deprecated(note = "use #[mvar_generator] instead")]
#[proc_macro_attribute]
pub fn mvar_fn(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as ItemFn);
    TokenStream::from(expand_generator(input))
}

/// Binds an `#[mvar]` or `#[mvar_entry]` function to its generated pipeline wrapper.
///
/// For [`mvar`], the wrapper executes eagerly. For [`mvar_entry`], calling
/// the wrapper or the annotated function directly builds a lazy recipe.
///
/// # Example
///
/// ```ignore
/// let run_sum = bind!(sum);
/// let total = run_sum(&ctx, 1, 11);
/// ```
#[proc_macro]
pub fn bind(input: TokenStream) -> TokenStream {
    bind::expand_bind(input)
}

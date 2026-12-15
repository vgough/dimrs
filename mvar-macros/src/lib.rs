//! Proc macros for the mvar dimensional programming model.
//!
//! - [`mvar_entry`] annotates a pipeline entry function: non-dimensional I/O,
//!   constructs an Ironbeam pipeline lazily, and returns [`Recipe`].
//! - [`mvar`] rewrites an annotated function into an Ironbeam pipeline
//!   (callable via [`bind`]).
//! - [`mvar_generator`] turns a producer function returning `PCollection<T>`
//!   into a dimensional constructor usable inside `#[mvar]` / `#[mvar_entry]`
//!   functions.
//! - [`bind`] resolves an `#[mvar]` / `#[mvar_entry]` function to its generated
//!   wrapper.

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
/// An entry function:
/// - takes `&MvarCtx` as its first parameter;
/// - must return `Recipe<T>` (or `Recipe<T, E>`);
/// - must not take or return dimensional (`PCollection<_>`) values;
/// - begins a fresh Ironbeam pipeline on each call and returns a lazy
///   `Recipe<T, E>` without running it until accessed;
/// - may use generators (`#[mvar_generator]`) and other mvar operations in its body.
///
/// Unlike [`mvar`], callers invoke the annotated function directly — no
/// [`bind`] is required (though `bind!` still works).
///
/// ```ignore
/// #[mvar_entry]
/// fn sum(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<i64> {
///     let i = range(ctx, min, max);
///     #[scoped] // shorthand for function scope, same as #[scoped(min, max)]
///     let mut total: i64;
///     total += i;
///     total
/// }
///
/// let pending = sum(&ctx, 1, 11);
/// println!("{}", pending.explain()?);
/// let total = pending.run()?; // runs the pipeline and caches the result
/// ```
#[proc_macro_attribute]
pub fn mvar_entry(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as ItemFn);
    TokenStream::from(expand_entry(input))
}

/// Rewrites an annotated function into an Ironbeam pipeline graph.
///
/// The function must take `MvarCtx` as its first parameter.
/// `let` bindings whose RHS is a call to a `#[mvar_generator]` function with
/// `ctx` as the first argument are treated as dimensional variables.
///
/// Prefer [`mvar_entry`] for top-level programs that should run the pipeline
/// when called directly. Use [`mvar`] when you want the original body retained
/// for type-checking and the pipeline wrapper accessed via [`bind`].
#[proc_macro_attribute]
pub fn mvar(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let input = parse_macro_input!(item as ItemFn);
    TokenStream::from(expand_mvar(input))
}

/// Marks a function as an mvar dimensional constructor ("generator").
///
/// The annotated function must take `&MvarCtx` as its first parameter and
/// return `PCollection<T>`, e.g.:
///
/// ```ignore
/// #[mvar_generator]
/// fn range(ctx: &MvarCtx, min: i64, max: i64) -> PCollection<i64> {
///     source(ctx, min..max)
/// }
/// ```
///
/// The macro produces two public items named `range`: a scalar surface
/// function (`fn range(ctx, min, max) -> i64`, in the value namespace) used
/// to type-check call sites, and a producer carrier (an empty `enum range`,
/// in the type namespace) whose `range::produce(...)` associated function
/// returns the real `PCollection<i64>` and is what `#[mvar]` synthesis
/// calls. Any crate can define new generators this way without modifying
/// `mvar` itself.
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
/// For [`mvar_entry`] functions this is optional — calling the annotated
/// function directly already runs the pipeline.
///
/// # Example
///
/// ```ignore
/// let top_word = bind!(top_word);
/// top_word(&ctx, filename);
/// ```
#[proc_macro]
pub fn bind(input: TokenStream) -> TokenStream {
    bind::expand_bind(input)
}

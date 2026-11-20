//! Built-in dimensional constructors ("generators") and helpers.
//!
//! These mirror the Go `mvar` package API. Each `#[mvar_generator]` function
//! below is a normal user of the public generator mechanism — nothing here
//! is special-cased by `mvar-macros`. Third-party crates can define their
//! own generators the exact same way; see [`crate::mvar_generator`].

use crate::{mvar_generator, source, Element, MvarCtx, PCollection};

/// Reads lines from a file, yielding one dimensional step per line.
#[mvar_generator]
pub fn read_lines(ctx: &MvarCtx, filename: &str) -> PCollection<String> {
    let content =
        std::fs::read_to_string(filename).expect("mvar: read_lines failed to read file");
    let lines: Vec<String> = content.lines().map(str::to_string).collect();
    source(ctx, lines)
}

/// Expands an iterator into a dimensional sequence.
#[mvar_generator]
pub fn from_seq<T>(ctx: &MvarCtx, iter: impl IntoIterator<Item = T>) -> PCollection<T>
where
    T: Element + Clone + Sync,
{
    source(ctx, iter)
}

/// Yields each integer in the half-open range `[min, max)`.
#[mvar_generator]
pub fn range(ctx: &MvarCtx, min: i64, max: i64) -> PCollection<i64> {
    source(ctx, min..max)
}

/// Defines a scoped reduction variable grouped by `basis`.
///
/// Placeholder: returns `initial` unchanged.
pub fn scoped<T>(_basis: &impl std::any::Any, initial: T) -> T {
    initial
}

/// Lifts a zero-dimensional scalar into the mvar program.
pub fn singleton<T>(value: T) -> T {
    value
}

/// Constrains dimensional combinations to those satisfying `cond`.
///
/// When `cond` equates keys from two independent dimensions (for example,
/// `select(user.0 == order.0)`), the macro compiles it into an inner join.
/// When `cond` references a single dimension, it compiles into a filter.
pub fn select(_cond: bool) {}

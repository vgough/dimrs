//! Built-in dimensional constructors and helpers.
//!
//! These mirror the Go `mvar` package API. Until macro expansion is
//! implemented, each function is a sequential placeholder that lets source
//! programs type-check and run with stub semantics.

use crate::{mvar_fn, MvarCtx};

/// Reads lines from a file, yielding one line per dimensional step.
///
/// Placeholder: returns only the first line of the file.
#[mvar_fn]
pub fn read_lines(_ctx: &MvarCtx, filename: &str) -> std::io::Result<String> {
    let content = std::fs::read_to_string(filename)?;
    Ok(content
        .lines()
        .next()
        .unwrap_or_default()
        .to_string())
}

/// Expands an iterator into a dimensional sequence.
///
/// Placeholder: returns the first element, or the type's default value.
#[mvar_fn]
pub fn from_seq<T>(_ctx: &MvarCtx, iter: impl IntoIterator<Item = T>) -> T
where
    T: Default,
{
    iter.into_iter().next().unwrap_or_default()
}

/// Yields each integer in the half-open range `[min, max)`.
///
/// Placeholder: returns the first value in the range, or `0` if empty.
#[mvar_fn]
pub fn range(_ctx: &MvarCtx, min: i64, max: i64) -> i64 {
    (min..max).next().unwrap_or_default()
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

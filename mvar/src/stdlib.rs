//! Built-in dimensional constructors ("generators") and helpers.
//!
//! These mirror the Go `mvar` package API. Each `#[mvar_generator]` function
//! below is a normal user of the public generator mechanism — nothing here
//! is special-cased by `mvar-macros`. Third-party crates can define their
//! own generators the exact same way; see [`crate::mvar_generator`].

use std::io::BufRead;

use crate::{mvar_generator, source, streaming_source, Element, MvarCtx, PCollection};

/// Reads lines from a file on the fly, streaming one line at a time.
///
/// The file is not opened until the pipeline executes; lines are read lazily
/// through a [`std::io::BufReader`] rather than loading the entire file into
/// memory.
#[mvar_generator]
pub fn read_lines(ctx: &MvarCtx, filename: &str) -> PCollection<String> {
    let path = std::path::PathBuf::from(filename);
    let digest = format!("read_lines:{filename}");
    streaming_source(ctx, digest, move || {
        let file = std::fs::File::open(&path).map_err(|e| {
            std::io::Error::new(
                e.kind(),
                format!("mvar: read_lines failed to open '{}': {e}", path.display()),
            )
        })?;
        let path_display = path.display().to_string();
        Ok(std::io::BufReader::new(file).lines().map(move |line| {
            line.map_err(|e| {
                std::io::Error::new(
                    e.kind(),
                    format!("mvar: read_lines failed to read '{path_display}': {e}"),
                )
            })
        }))
    })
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
/// When `basis` is a dimensional variable, this defines a keyed partial
/// reduction grouped by unique values of `basis`. When `basis` is a function
/// parameter (or tuple of parameters), this defines a function-scoped reduction
/// over the entire call.
///
/// Placeholder: returns `initial` unchanged.
pub fn scoped<B: ?Sized, T>(_basis: &B, initial: T) -> T {
    initial
}

/// Constrains dimensional combinations to those satisfying `cond`.
///
/// When `cond` equates keys from two independent dimensions (for example,
/// `select(user.0 == order.0)`), the macro compiles it into an inner join.
/// When `cond` references a single dimension, it compiles into a filter.
pub fn select(_cond: bool) {}

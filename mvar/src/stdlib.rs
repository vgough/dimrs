//! Built-in dimensional constructors ("generators") and helpers.
//!
//! Use [`range`] for integers, [`from_seq`] for an iterator or collection,
//! and [`read_lines`] for a file. These generators use the same
//! [`crate::mvar_generator`] API available to other crates.
//!
//! Inside a pipeline, the macro uses the generator's `produce` method to
//! process every element. A direct call outside a pipeline collects the
//! source and returns its first element, panicking on failure or empty input.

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

/// Filters or joins streams inside an `#[mvar_entry]` or `#[mvar]` body.
/// This function has no effect when called outside a pipeline.
///
/// When `cond` equates keys from two independent dimensions (for example,
/// `select(user.0 == order.0)`), the macro compiles it into an inner join.
/// When `cond` references a single dimension, it compiles into a filter.
///
/// # Outer joins
///
/// List the variables that may be missing in `#[or_default(...)]`. Each
/// missing value is filled with `Default::default()`. Default the right side
/// for a left join, the left side for a right join, or both for a full join.
/// An annotated statement accepts only equality joins. Put filters in a
/// separate `select` statement.
///
/// ```
/// use mvar::{from_seq, mvar_entry, select, MvarCtx, Recipe};
///
/// #[mvar_entry]
/// fn amounts(
///     ctx: &MvarCtx,
///     users: Vec<u32>,
///     orders: Vec<(u32, u32)>,
/// ) -> Recipe<Vec<(u32, u32)>> {
///     let user = from_seq(ctx, users);
///     let order = from_seq(ctx, orders);
///     #[or_default(order)]
///     select(user == order.0);
///
///     #[reduce]
///     let mut rows: Vec<(u32, u32)>;
///     rows.push((user, order.1));
///     rows
/// }
///
/// fn main() -> anyhow::Result<()> {
///     let ctx = MvarCtx::new();
///     let mut rows = amounts(&ctx, vec![1, 2], vec![(1, 100)]).run()?;
///     rows.sort();
///     assert_eq!(rows, vec![(1, 100), (2, 0)]);
///     Ok(())
/// }
/// ```
pub fn select(_cond: bool) {}

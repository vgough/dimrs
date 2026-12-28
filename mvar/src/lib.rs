//! Dimensional programming in Rust via proc macros.
//!
//! Inside an [`mvar_entry`] function, a *dimensional variable* stands for
//! each value in a stream. Here [`range`] supplies the integers 1 through 10
//! and `#[reduce]` adds them to a single total.
//!
//! ```
//! use mvar::{mvar_entry, range, MvarCtx, Recipe};
//!
//! #[mvar_entry]
//! fn sum(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<i64> {
//!     let i = range(ctx, min, max);
//!     #[reduce]
//!     let mut total: i64;
//!     total += i;
//!     total
//! }
//!
//! fn main() -> anyhow::Result<()> {
//!     let ctx = MvarCtx::new();
//!     let pending = sum(&ctx, 1, 11);
//!     assert!(!pending.is_evaluated());
//!     assert_eq!(pending.run()?, 55);
//!     Ok(())
//! }
//! ```
//!
//! Calling `sum` builds an [Ironbeam](https://github.com/nhubbard/ironbeam)
//! pipeline. The returned [`Recipe`] lets you inspect it before execution.
//! See [`stdlib`] for built-in generators and [`select`] for filters and joins.
//! Use [`mvar_generator`] to add a generator. For eager execution, see
//! [`macro@mvar`] and [`bind!`].

// `#[mvar]`, `#[mvar_entry]`, and `#[mvar_generator]` expand to code that
// references this crate via absolute `::mvar::...` paths, so that the same
// expansion works no matter which crate the annotated function lives in.
// This crate's own `stdlib` module uses these macros too, so it needs to be
// able to resolve `::mvar` as itself.
extern crate self as mvar;

pub use ironbeam::{Element, Graph, JobConfig, PCollection, Pipeline, PlanDecision, PlanSummary};
pub use mvar_macros::{bind, mvar, mvar_entry, mvar_fn, mvar_generator};

#[doc(hidden)]
pub mod __private {
    pub use crate::runtime::*;
}

pub mod recipe;
pub mod registry;
mod runtime;
pub mod stdlib;

pub use recipe::Recipe;
pub use stdlib::{from_seq, range, read_lines, select};

/// Execution mode for an mvar pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExecutionMode {
    /// Run the pipeline sequentially.
    #[default]
    Sequential,
    /// Use the available parallelism, falling back to one worker.
    Parallel,
}

impl ExecutionMode {
    /// Builds an Ironbeam [`JobConfig`](ironbeam::JobConfig) matching this execution mode.
    pub(crate) fn job_config(self) -> ironbeam::JobConfig {
        match self {
            ExecutionMode::Sequential => ironbeam::JobConfig::default(),
            ExecutionMode::Parallel => {
                let parallelism = std::thread::available_parallelism()
                    .map(std::num::NonZeroUsize::get)
                    .unwrap_or(1);
                ironbeam::JobConfig {
                    parallelism,
                    ..ironbeam::JobConfig::default()
                }
            }
        }
    }
}

/// Collects a terminal Ironbeam `Output<T>` using the configured execution mode.
pub(crate) fn collect_output<T: Element>(
    output: &ironbeam::Output<T>,
    mode: ExecutionMode,
) -> anyhow::Result<Vec<T>> {
    let (values, _handle) = ironbeam::DirectRunner.run_collect(output, &mode.job_config())?;
    Ok(values)
}

/// Context for building and running mvar pipelines.
///
/// Holds the Ironbeam `Pipeline` that `#[mvar_entry]` / `#[mvar]` functions
/// compile into, and that `#[mvar_generator]` producers attach source nodes to.
#[derive(Default)]
pub struct MvarCtx {
    mode: ExecutionMode,
    function_name: std::cell::Cell<Option<&'static str>>,
    pipeline: std::cell::RefCell<Pipeline>,
    next_key: std::cell::Cell<usize>,
}

impl std::fmt::Debug for MvarCtx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MvarCtx")
            .field("mode", &self.mode)
            .field("function_name", &self.function_name.get())
            .finish_non_exhaustive()
    }
}

impl MvarCtx {
    /// Creates a context with the default sequential execution mode.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a context with the given execution mode.
    pub fn with_mode(mode: ExecutionMode) -> Self {
        Self {
            mode,
            ..Self::default()
        }
    }

    /// Returns the configured execution mode.
    pub fn execution_mode(&self) -> ExecutionMode {
        self.mode
    }

    /// Returns the Ironbeam `Pipeline` that `#[mvar_entry]` / `#[mvar]` and
    /// `#[mvar_generator]` code attaches nodes to.
    ///
    /// `Pipeline` is a cheap `Arc`-backed handle, so clones share the same
    /// underlying graph.
    pub fn pipeline(&self) -> Pipeline {
        self.pipeline.borrow().clone()
    }

    /// Returns the fully qualified name of the most recently entered pipeline
    /// function, or `None` before the first call or after [`Self::clear_function`].
    pub fn function_name(&self) -> Option<&'static str> {
        self.function_name.get()
    }

    /// Records the active entry function for this context and resets the
    /// pipeline graph, so repeated calls through the same `MvarCtx` don't
    /// accumulate unrelated nodes.
    pub fn enter_function(ctx: &Self, name: &'static str) {
        ctx.function_name.set(Some(name));
        *ctx.pipeline.borrow_mut() = Pipeline::default();
        ctx.next_key.set(0);
    }

    /// Returns a unique node key for the current pipeline graph.
    pub fn next_key(&self, prefix: &str) -> String {
        let id = self.next_key.get();
        self.next_key.set(id + 1);
        format!("{prefix}_{id}")
    }

    /// Clears the active entry function name.
    pub fn clear_function(&self) {
        self.function_name.set(None);
    }

    /// Collects an Ironbeam `PCollection` using the configured execution mode.
    pub fn collect<T>(&self, coll: PCollection<T>) -> anyhow::Result<Vec<T>>
    where
        T: Element,
    {
        use ironbeam::DirectCollectExt;
        let out = match self.execution_mode() {
            ExecutionMode::Sequential => coll.collect_seq(),
            ExecutionMode::Parallel => {
                let parallelism = std::thread::available_parallelism()
                    .map(std::num::NonZeroUsize::get)
                    .unwrap_or(1);
                coll.collect_par(parallelism)
            }
        };
        Ok(out?)
    }
}

/// Builds a `PCollection<T>` source from an in-memory iterator, attached to
/// `ctx`'s pipeline.
///
/// The iterator is consumed while building the source. Use [`streaming_source`]
/// to defer opening the input until execution.
///
/// ```
/// use mvar::{mvar_generator, source, MvarCtx, PCollection};
///
/// #[mvar_generator]
/// fn evens(ctx: &MvarCtx, min: i64, max: i64) -> PCollection<i64> {
///     source(ctx, (min..max).filter(|n| n % 2 == 0))
/// }
///
/// fn main() -> anyhow::Result<()> {
///     let ctx = MvarCtx::new();
///     let values = evens::produce(&ctx, 1, 7);
///     assert_eq!(ctx.collect(values)?, vec![2, 4, 6]);
///     Ok(())
/// }
/// ```
pub fn source<T, I>(ctx: &MvarCtx, iter: I) -> PCollection<T>
where
    T: Element + Clone + Sync,
    I: IntoIterator<Item = T>,
{
    ctx.pipeline()
        .from_iter(&ctx.next_key("source"), iter)
        .expect("mvar: failed to create source")
}

/// Builds a lazily-streamed `PCollection<T>` source attached to `ctx`'s
/// pipeline.
///
/// The pipeline calls `open` during execution to obtain an iterator that
/// yields elements on demand.
///
/// `config_digest` identifies the source configuration for Ironbeam planning
/// and checkpointing; if empty, the generated node key is used as a fallback.
pub fn streaming_source<T, I, E, F>(
    ctx: &MvarCtx,
    config_digest: impl Into<String>,
    open: F,
) -> PCollection<T>
where
    T: Element,
    E: std::fmt::Display,
    I: Iterator<Item = Result<T, E>> + Send + 'static,
    F: Fn() -> Result<I, E> + Send + Sync + 'static,
{
    let key = ctx.next_key("source");
    let digest = config_digest.into();
    let digest = if digest.is_empty() {
        key.clone()
    } else {
        digest
    };
    let err_key = key.clone();
    ctx.pipeline()
        .bounded_source(
            &key,
            ironbeam::SourceProgress {
                stable_split_id: true,
                replay: ironbeam::Replay::AtLeastOnce,
                reports_event_time: false,
            },
            digest,
            None,
            move || {
                let iter =
                    open().map_err(|e| ironbeam::Error::io(&err_key, "mvar", e.to_string()))?;
                let item_key = err_key.clone();
                Ok(Box::new(iter.map(move |res| {
                    res.map_err(|e| ironbeam::Error::io(&item_key, "mvar", e.to_string()))
                })) as ironbeam::TypedSourceIterator<T>)
            },
        )
        .expect("mvar: failed to create streaming source")
}

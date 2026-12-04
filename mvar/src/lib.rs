//! Dimensional programming in Rust via proc macros.
//!
//! Programs annotated with [`mvar_entry`] (or [`mvar`]) operate over
//! *dimensional variables* — values that represent an entire set of
//! possibilities. The macro rewrites sequential-looking code into an
//! [Ironbeam](https://github.com/nhubbard/ironbeam) pipeline.
//!
//! - [`mvar_entry`]: top-level entry — non-dimensional I/O; builds a lazy
//!   pipeline returning [`Recipe`].
//! - [`mvar_generator`]: builds a dimensional value from non-dimensional inputs
//!   (e.g. [`range`]); definable by any crate.
//! - [`mvar`]: pipeline body retained for type-checking; run via [`bind`].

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
    pub use ironbeam::v5::prelude::*;
}

pub mod recipe;
pub mod registry;
pub mod stdlib;

pub use recipe::Recipe;
pub use stdlib::{from_seq, range, read_lines, scoped, select};

/// Execution mode for an mvar pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExecutionMode {
    /// Run the pipeline sequentially (`collect_seq`).
    #[default]
    Sequential,
    /// Run the pipeline in parallel (`collect_par`).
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

    /// Returns the fully-qualified name of the `#[mvar_entry]` / `#[mvar]`
    /// function currently executing, if any.
    ///
    /// Set by generated `mvar_impl` wrappers at pipeline entry.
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
/// This is the standard building block for `#[mvar_generator]` producers:
///
/// ```ignore
/// #[mvar_generator]
/// fn range(ctx: &MvarCtx, min: i64, max: i64) -> PCollection<i64> {
///     source(ctx, min..max)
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
/// Unlike [`source`], which eagerly collects an in-memory iterator into a `Vec`,
/// `open` is only called when the pipeline executes and returns an iterator
/// yielding elements on demand one at a time.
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

/// Generic closure-driven combiner used by macro-expanded reductions.
pub struct Fold<Init, Step, Merge> {
    pub init: Init,
    pub step: Step,
    pub merge: Merge,
}

impl<V, A, Init, Step, Merge> ironbeam::CombineFn<V, A, A> for Fold<Init, Step, Merge>
where
    V: Element,
    A: Element + Clone,
    Init: Fn() -> A + Send + Sync + 'static,
    Step: Fn(A, V) -> A + Send + Sync + 'static,
    Merge: Fn(A, A) -> A + Send + Sync + 'static,
{
    fn create(&self) -> A {
        (self.init)()
    }

    fn add_input(&self, acc: &mut A, v: V) {
        *acc = (self.step)(acc.clone(), v);
    }

    fn merge(&self, acc: &mut A, other: A) {
        *acc = (self.merge)(acc.clone(), other);
    }

    fn finish(&self, acc: A) -> A {
        acc
    }
}

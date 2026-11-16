//! Dimensional programming in Rust via proc macros.
//!
//! Programs annotated with [`mvar_entry`] (or [`mvar`]) operate over
//! *dimensional variables* — values that represent an entire set of
//! possibilities. The macro rewrites sequential-looking code into an
//! [Ironbeam](https://github.com/nhubbard/ironbeam) pipeline.
//!
//! - [`mvar_entry`]: top-level entry — non-dimensional I/O; begins and runs the
//!   pipeline on each call.
//! - [`mvar_generator`]: builds a dimensional value from non-dimensional inputs
//!   (e.g. [`range`]); definable by any crate.
//! - [`mvar`]: pipeline body retained for type-checking; run via [`bind`].

// `#[mvar]`, `#[mvar_entry]`, and `#[mvar_generator]` expand to code that
// references this crate via absolute `::mvar::...` paths, so that the same
// expansion works no matter which crate the annotated function lives in.
// This crate's own `stdlib` module uses these macros too, so it needs to be
// able to resolve `::mvar` as itself.
extern crate self as mvar;

pub use ironbeam::{Element, PCollection, Pipeline};
pub use mvar_macros::{bind, mvar, mvar_entry, mvar_fn, mvar_generator};

pub mod registry;
pub mod stdlib;

pub use stdlib::{from_seq, range, read_lines, scoped, singleton};

/// Execution mode for an mvar pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExecutionMode {
    /// Run the pipeline sequentially (`collect_seq`).
    #[default]
    Sequential,
    /// Run the pipeline in parallel (`collect_par`).
    Parallel,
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
    }

    /// Clears the active entry function name.
    pub fn clear_function(&self) {
        self.function_name.set(None);
    }

    /// Collects an Ironbeam `PCollection` using the configured execution mode.
    pub fn collect<T>(&self, coll: PCollection<T>) -> anyhow::Result<Vec<T>>
    where
        T: Element + Send + Sync + 'static,
    {
        match self.execution_mode() {
            ExecutionMode::Sequential => coll.collect_seq(),
            ExecutionMode::Parallel => coll.collect_par(None, None),
        }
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
    T: Element,
    I: IntoIterator<Item = T>,
{
    ironbeam::from_iter(&ctx.pipeline(), iter)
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
    A: Element,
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

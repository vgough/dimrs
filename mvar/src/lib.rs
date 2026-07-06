//! Dimensional programming in Rust via proc macros.
//!
//! Programs annotated with [`mvar`] operate over *dimensional variables* — values
//! that represent an entire set of possibilities. The macro rewrites sequential-
//! looking code into an [Ironbeam](https://github.com/nhubbard/ironbeam) pipeline.

pub use mvar_macros::{bind, mvar, mvar_fn};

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
/// Holds the Ironbeam `Pipeline` that `#[mvar]` functions compile into.
#[derive(Debug, Default)]
pub struct MvarCtx {
    mode: ExecutionMode,
    function_name: std::cell::Cell<Option<&'static str>>,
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

    /// Returns the registry name of the `#[mvar]` entry function currently
    /// executing, if any.
    ///
    /// Set by generated `mvar_impl` wrappers at pipeline entry.
    pub fn function_name(&self) -> Option<&'static str> {
        self.function_name.get()
    }

    /// Records the active entry function for this context.
    pub fn enter_function(ctx: &Self, name: &'static str) {
        ctx.function_name.set(Some(name));
    }

    /// Clears the active entry function name.
    pub fn clear_function(&self) {
        self.function_name.set(None);
    }

    /// Collects an Ironbeam `PCollection` using the configured execution mode.
    pub fn collect<T>(&self, coll: ironbeam::PCollection<T>) -> anyhow::Result<Vec<T>>
    where
        T: ironbeam::Element + Send + Sync + 'static,
    {
        match self.execution_mode() {
            ExecutionMode::Sequential => coll.collect_seq(),
            ExecutionMode::Parallel => coll.collect_par(None, None),
        }
    }
}

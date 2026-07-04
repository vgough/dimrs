//! Dimensional programming in Rust via proc macros.
//!
//! Programs annotated with [`mvar`] operate over *dimensional variables* — values
//! that represent an entire set of possibilities. The macro rewrites sequential-
//! looking code into an [Ironbeam](https://github.com/nhubbard/ironbeam) pipeline.
//!
//! # Example (future)
//!
//! ```ignore
//! use mvar::{mvar, mvar_fn, MvarCtx};
//!
//! #[mvar_fn]
//! fn range(ctx: &MvarCtx, start: i32, end: i32) -> impl Iterator<Item = i32> {
//!     start..end
//! }
//!
//! #[mvar]
//! fn example(ctx: &MvarCtx) {
//!     let x = range(ctx, 0, 5);
//!     // ...
//! }
//! ```

pub use mvar_macros::{mvar, mvar_fn};

pub mod stdlib;

pub use stdlib::{bind, from_seq, read_lines, reduction, singleton};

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
/// Placeholder until Ironbeam integration is wired up.
#[derive(Debug, Default)]
pub struct MvarCtx {
    mode: ExecutionMode,
}

impl MvarCtx {
    /// Creates a context with the default sequential execution mode.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a context with the given execution mode.
    pub fn with_mode(mode: ExecutionMode) -> Self {
        Self { mode }
    }

    /// Returns the configured execution mode.
    pub fn execution_mode(&self) -> ExecutionMode {
        self.mode
    }
}

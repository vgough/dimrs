//! IR for analyzed mvar programs.
#![allow(dead_code)]

use syn::punctuated::Punctuated;
use syn::token::Comma;
use syn::{Expr, Ident, Path};

/// Analyzed mvar program.
pub struct MvarProgram {
    pub ctx_name: Ident,
    pub dimension: Dimension,
    pub kind: ProgramKind,
}

/// Supported program shapes.
pub enum ProgramKind {
    /// Reduce a dimension into a singleton via `+=` (optional `if` filter).
    Sum {
        singleton: Singleton,
        filter: Option<Expr>,
        sum_expr: Expr,
        return_ident: Ident,
    },
    /// Run side-effect statements once per dimensional value, then return a
    /// non-dimensional result (e.g. `Ok(())`).
    Foreach {
        effects: Vec<Expr>,
        return_expr: Expr,
    },
}

/// A dimensional binding, e.g. `let i = range(ctx, min, max);`.
///
/// `callee` and `args` are captured verbatim from the source call so
/// synthesis can rewrite the callee to its generator's `produce` method
/// (see [`crate::naming::producer_path`]) without knowing the generator
/// ahead of time. Any `#[mvar_generator]` function, from any crate, works
/// this way.
pub struct Dimension {
    pub name: Ident,
    pub callee: Path,
    pub args: Punctuated<Expr, Comma>,
}

pub struct Singleton {
    pub name: Ident,
    pub init: Expr,
}

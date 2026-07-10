//! IR for analyzed mvar programs.
#![allow(dead_code)]

use syn::punctuated::Punctuated;
use syn::token::Comma;
use syn::{Expr, Ident, Path};

/// Analyzed mvar program for the supported linear-sum subset.
pub struct MvarProgram {
    pub ctx_name: Ident,
    pub dimension: Dimension,
    pub singleton: Singleton,
    pub filter: Option<Expr>,
    pub sum_expr: Expr,
    pub return_ident: Ident,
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

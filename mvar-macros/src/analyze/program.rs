//! IR for analyzed mvar programs.
#![allow(dead_code)]

use syn::punctuated::Punctuated;
use syn::token::Comma;
use syn::{Expr, Ident, Path};

/// Analyzed mvar program.
pub struct MvarProgram {
    pub ctx_name: Ident,
    pub dimension: Dimension,
    pub steps: Vec<DimStep>,
    pub scoped: Option<ScopedReduction>,
    pub kind: ProgramKind,
}

impl MvarProgram {
    /// Returns the name of the active dimensional variable after all `steps`.
    pub fn active_dim_name(&self) -> &Ident {
        self.steps
            .last()
            .map(DimStep::name)
            .unwrap_or(&self.dimension.name)
    }
}

/// A chained transformation step on the current dimensional variable.
pub enum DimStep {
    /// Dependent generator call: `let <name> = gen(ctx, <non_ctx_args>...)`
    /// where `<non_ctx_args>` reference `input_dim`.
    FlatMap {
        name: Ident,
        input_dim: Ident,
        callee: Path,
        non_ctx_args: Vec<Expr>,
    },
    /// Scalar transformation: `let <name> = <expr>` where `<expr>` references `input_dim`.
    Map {
        name: Ident,
        input_dim: Ident,
        expr: Expr,
    },
}

impl DimStep {
    pub fn name(&self) -> &Ident {
        match self {
            DimStep::FlatMap { name, .. } | DimStep::Map { name, .. } => name,
        }
    }
}

/// Supported program shapes.
pub enum ProgramKind {
    /// Reduce a dimension (or scoped partial reduction) into a singleton via `+=`
    /// (with an optional `if` filter).
    Sum {
        singleton: Singleton,
        filter: Option<Expr>,
        sum_expr: Expr,
        return_ident: Ident,
    },
    /// Collect a dimension (or scoped partial reduction) into a singleton `Vec`
    /// via `.push(...)` (with an optional `if` filter).
    Collect {
        singleton: Singleton,
        filter: Option<Expr>,
        push_expr: Expr,
        return_ident: Ident,
    },
    /// Conditional reduction into one or more singletons.
    ConditionalReduce {
        singletons: Vec<Singleton>,
        cond: Expr,
        assignments: Vec<SingletonAssign>,
        return_idents: Vec<Ident>,
    },
    /// Run side-effect statements once per dimensional value, then return a
    /// non-dimensional result (e.g. `Ok(())`).
    Foreach {
        effects: Vec<Expr>,
        return_expr: Expr,
    },
}

/// Keyed partial reduction declared with `scoped(&basis, init)` and accumulated via `+=`.
pub struct ScopedReduction {
    pub name: Ident,
    pub basis: Ident,
    pub init: Expr,
    pub filter: Option<Expr>,
    pub add_expr: Expr,
}

/// Assignment to a singleton inside a conditional reduction (`target = value;`).
pub struct SingletonAssign {
    pub target: Ident,
    pub value: Expr,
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

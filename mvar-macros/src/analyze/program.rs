//! IR for analyzed mvar programs.
#![allow(dead_code)]

use proc_macro2::TokenStream;
use quote::quote;
use syn::punctuated::Punctuated;
use syn::token::Comma;
use syn::{Expr, Ident, Path, Type};

/// Identifier for a pipeline stream during analysis and synthesis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StreamId(pub usize);

/// Binding pattern representing the dimensional variables carried by a stream.
///
/// A single dimension is `Ident(x)`. Joining two streams produces
/// `Pair(left, right)`, which nests naturally for N-way joins.
#[derive(Clone)]
pub enum BindPat {
    Ident(Ident),
    Pair(Box<BindPat>, Box<BindPat>),
}

impl BindPat {
    /// Collects all bound identifiers in left-to-right order.
    pub fn idents(&self) -> Vec<&Ident> {
        let mut out = Vec::new();
        self.collect_idents(&mut out);
        out
    }

    fn collect_idents<'a>(&'a self, out: &mut Vec<&'a Ident>) {
        match self {
            BindPat::Ident(id) => out.push(id),
            BindPat::Pair(l, r) => {
                l.collect_idents(out);
                r.collect_idents(out);
            }
        }
    }

    /// Returns true if `ident` is bound by this pattern.
    pub fn contains(&self, ident: &Ident) -> bool {
        match self {
            BindPat::Ident(id) => id == ident,
            BindPat::Pair(l, r) => l.contains(ident) || r.contains(ident),
        }
    }

    /// Renders this binding as a tuple/ident pattern or expression (both have
    /// identical syntax in Rust, e.g. `user` or `(user, order)`).
    pub fn to_tokens(&self) -> TokenStream {
        match self {
            BindPat::Ident(id) => quote! { #id },
            BindPat::Pair(l, r) => {
                let lt = l.to_tokens();
                let rt = r.to_tokens();
                quote! { (#lt, #rt) }
            }
        }
    }
}

/// Analyzed mvar program.
pub struct MvarProgram {
    pub ctx_name: Ident,
    pub ops: Vec<StreamOp>,
    pub final_stream: StreamId,
    pub final_pat: BindPat,
    pub keyed: Option<KeyedReduction>,
    pub has_or_default: bool,
    pub kind: ProgramKind,
}

/// Join semantics for a [`StreamOp::Join`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinKind {
    Inner,
    Left,
    Right,
    Full,
}

/// A pipeline operation that creates or transforms a stream.
pub enum StreamOp {
    /// Independent root generator call: `let <dim.name> = gen(ctx, ...)`.
    Source { id: StreamId, dim: Dimension },
    /// Dependent generator call: `let <output_name> = gen(ctx, <non_ctx_args>...)`
    /// where `<non_ctx_args>` reference `stream`.
    FlatMap {
        stream: StreamId,
        input_pat: BindPat,
        output_name: Ident,
        callee: Path,
        non_ctx_args: Vec<Expr>,
    },
    /// Scalar transformation: `let <output_name> = <expr>` where `<expr>`
    /// references `stream`.
    Map {
        stream: StreamId,
        input_pat: BindPat,
        output_name: Ident,
        expr: Expr,
    },
    /// Single-stream filter: `select(<predicate>)`.
    Filter {
        stream: StreamId,
        input_pat: BindPat,
        predicate: Expr,
    },
    /// Pass-through side-effect on a stream (e.g. `println!("{user:?}")` before
    /// a reduction).
    Inspect {
        stream: StreamId,
        input_pat: BindPat,
        effect: Expr,
    },
    /// Equi-join between two independent streams: `select(<left_key> == <right_key>)`,
    /// optionally annotated with `#[or_default(...)]` for left/right/full outer joins.
    Join {
        kind: JoinKind,
        out_id: StreamId,
        left: StreamId,
        left_pat: BindPat,
        left_keys: Vec<Expr>,
        right: StreamId,
        right_pat: BindPat,
        right_keys: Vec<Expr>,
    },
}

/// Supported program shapes.
pub enum ProgramKind {
    /// Reduce a dimension (or keyed partial reduction) into a global `#[reduce]`
    /// binding via `+=` (with an optional `if` filter).
    Sum {
        target: ReduceBinding,
        filter: Option<Expr>,
        sum_expr: Expr,
        return_ident: Ident,
    },
    /// Collect a dimension (or keyed partial reduction) into a global `#[reduce]`
    /// `Vec` binding via `.push(...)` (with an optional `if` filter).
    Collect {
        target: ReduceBinding,
        filter: Option<Expr>,
        push_expr: Expr,
        return_ident: Ident,
    },
    /// Conditional reduction into one or more global `#[reduce]` bindings.
    ConditionalReduce {
        targets: Vec<ReduceBinding>,
        cond: Expr,
        assignments: Vec<ReduceAssign>,
        return_idents: Vec<Ident>,
    },
    /// Run side-effect statements once per dimensional value, then return a
    /// non-dimensional result (e.g. `Ok(())`).
    Foreach {
        effects: Vec<Expr>,
        return_expr: Expr,
    },
}

/// Keyed partial reduction declared with `#[group_by(basis)]` and accumulated via `+=`.
pub struct KeyedReduction {
    pub name: Ident,
    pub basis: Ident,
    pub ty: Option<Type>,
    pub init: Option<Expr>,
    pub filter: Option<Expr>,
    pub add_expr: Expr,
}

/// Assignment to a `#[reduce]` binding inside a conditional reduction (`target = value;`).
pub struct ReduceAssign {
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

/// A global reduction binding declared with `#[reduce]`.
pub struct ReduceBinding {
    pub name: Ident,
    pub ty: Option<Type>,
    pub init: Option<Expr>,
}

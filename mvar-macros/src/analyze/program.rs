//! IR for analyzed mvar programs.
#![allow(dead_code)]

use syn::{Expr, Ident};

/// Analyzed mvar program for the supported linear-sum subset.
pub struct MvarProgram {
    pub ctx_name: Ident,
    pub dimension: Dimension,
    pub singleton: Singleton,
    pub filter: Option<Expr>,
    pub sum_expr: Expr,
    pub return_ident: Ident,
}

pub struct Dimension {
    pub name: Ident,
    pub constructor: Constructor,
}

pub enum Constructor {
    Range { min: Expr, max: Expr },
}

pub struct Singleton {
    pub name: Ident,
    pub init: Expr,
}

mod entry;
mod generator;
mod mvar;

pub use entry::expand_entry;
pub use generator::expand_generator;
pub use mvar::expand_mvar;

use crate::analyze::{OuterScopeCheck, ScopeBasis};
use syn::{Block, Expr, Pat, Stmt};

/// Rewrites the retained type-check block so function-scoped `scoped(...)`
/// basis borrows are checked at the top of the function (before any generator
/// moves owned parameters) and the later `scoped(...)` call uses `&()`.
pub(super) fn rewrite_typecheck_block(block: &Block, outer_scopes: &[OuterScopeCheck]) -> Block {
    if outer_scopes.is_empty() {
        return block.clone();
    }

    let mut new_stmts: Vec<Stmt> = Vec::with_capacity(block.stmts.len() + outer_scopes.len() * 2);

    for check in outer_scopes {
        match &check.basis {
            ScopeBasis::Single {
                ident,
                by_ref: true,
            } => {
                new_stmts.push(syn::parse_quote! { let _: &_ = &#ident; });
            }
            ScopeBasis::Single {
                ident,
                by_ref: false,
            } => {
                new_stmts.push(syn::parse_quote! { let _: &_ = #ident; });
            }
            ScopeBasis::Tuple(idents) => {
                for ident in idents {
                    new_stmts.push(syn::parse_quote! { let _ = &#ident; });
                }
            }
        }
    }

    for stmt in &block.stmts {
        let mut cloned = stmt.clone();
        if let Stmt::Local(local) = &mut cloned {
            if let Pat::Ident(pat) = &local.pat {
                if outer_scopes
                    .iter()
                    .any(|check| check.binding_name == pat.ident)
                {
                    if let Some(init) = &mut local.init {
                        if let Expr::Call(call) = init.expr.as_mut() {
                            if is_scoped_call(call) && call.args.len() == 2 {
                                call.args[0] = syn::parse_quote! { &() };
                            }
                        }
                    }
                }
            }
        }
        new_stmts.push(cloned);
    }

    Block {
        brace_token: block.brace_token,
        stmts: new_stmts,
    }
}

fn is_scoped_call(call: &syn::ExprCall) -> bool {
    matches!(call.func.as_ref(), Expr::Path(p) if p.path.is_ident("scoped"))
}

mod entry;
mod generator;
mod mvar;

pub use entry::expand_entry;
pub use generator::expand_generator;
pub use mvar::expand_mvar;

use crate::analyze::{parse_or_default_attrs, MvarProgram, ProgramKind};
use syn::{Block, Expr, Ident, Pat, Stmt};

/// Rewrites the retained type-check block by stripping `#[reduce]`,
/// `#[group_by(...)]`, and `#[or_default(...)]` attributes, validating
/// `#[group_by(...)]` keys and `#[or_default(...)]` `Default` bounds inline,
/// and filling in `Default::default()` for reduction bindings without an
/// explicit initializer.
pub(super) fn rewrite_typecheck_block(block: &Block, program: &MvarProgram) -> Block {
    if matches!(program.kind, ProgramKind::Foreach { .. })
        && program.keyed.is_none()
        && !program.has_or_default
    {
        return block.clone();
    }

    let mut new_stmts: Vec<Stmt> =
        Vec::with_capacity(block.stmts.len() + usize::from(program.keyed.is_some()));

    for stmt in &block.stmts {
        let mut cloned = stmt.clone();
        let mut default_checks: Vec<Ident> = Vec::new();
        match &mut cloned {
            Stmt::Local(local) => {
                let is_reduction = local
                    .attrs
                    .iter()
                    .any(|a| a.path().is_ident("reduce") || a.path().is_ident("group_by"));
                if is_reduction {
                    local
                        .attrs
                        .retain(|a| !a.path().is_ident("reduce") && !a.path().is_ident("group_by"));
                    if let Some(binding_ident) = local_binding_ident(&local.pat) {
                        if let Some(keyed) = &program.keyed {
                            if keyed.name == *binding_ident {
                                let basis = &keyed.basis;
                                new_stmts.push(syn::parse_quote! { let _ = &#basis; });
                            }
                        }
                    }
                    if local.init.is_none() {
                        local.init = Some(syn::LocalInit {
                            eq_token: Default::default(),
                            expr: Box::new(
                                syn::parse_quote! { ::core::default::Default::default() },
                            ),
                            diverge: None,
                        });
                    }
                }
            }
            Stmt::Expr(Expr::Call(call), _) => {
                if let Ok(idents) = parse_or_default_attrs(&call.attrs) {
                    default_checks = idents;
                }
                call.attrs.retain(|a| !a.path().is_ident("or_default"));
            }
            _ => {}
        }
        new_stmts.push(cloned);
        for ident in default_checks {
            new_stmts.push(syn::parse_quote! { ::mvar::__private::assert_default(&#ident); });
        }
    }

    Block {
        brace_token: block.brace_token,
        stmts: new_stmts,
    }
}

fn local_binding_ident(pat: &Pat) -> Option<&Ident> {
    match pat {
        Pat::Ident(p) => Some(&p.ident),
        Pat::Type(t) => local_binding_ident(&t.pat),
        _ => None,
    }
}

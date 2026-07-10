mod program;

pub use program::{Dimension, MvarProgram, Singleton};

use syn::{
    BinOp, Block, Expr, ItemFn, Pat, Stmt,
};

/// Analyzes an `#[mvar]` function body into a supported-program IR.
pub fn analyze(input: &ItemFn) -> Result<MvarProgram, String> {
    let ctx_name = extract_ctx_param(&input.sig)?;
    analyze_block(&ctx_name, &input.block)
}

fn extract_ctx_param(sig: &syn::Signature) -> Result<syn::Ident, String> {
    let first = sig
        .inputs
        .first()
        .ok_or_else(|| "mvar function must have at least one parameter".to_string())?;

    match first {
        syn::FnArg::Receiver(_) => {
            Err("mvar function must take MvarCtx as its first parameter, not self".to_string())
        }
        syn::FnArg::Typed(pat_type) => match &*pat_type.pat {
            Pat::Ident(pat) => Ok(pat.ident.clone()),
            _ => Err("mvar function ctx parameter must be a simple identifier".to_string()),
        },
    }
}

fn analyze_block(ctx_name: &syn::Ident, block: &Block) -> Result<MvarProgram, String> {
    let (body_stmts, return_expr) = split_tail_return(&block.stmts)?;

    let mut dimension = None;
    let mut singleton = None;
    let mut filter = None;
    let mut sum_expr = None;

    for stmt in body_stmts {
        match stmt {
            Stmt::Local(local) => {
                let pat = match &local.pat {
                    Pat::Ident(pat) => pat,
                    _ => {
                        return Err("mvar let bindings must use simple identifiers".to_string());
                    }
                };

                let Some(init) = &local.init else {
                    return Err(format!(
                        "mvar let binding `{}` must have an initializer",
                        pat.ident
                    ));
                };

                if is_ctx_first_call(&init.expr, ctx_name) {
                    if dimension.is_some() {
                        return Err("only one dimensional binding is supported".to_string());
                    }
                    dimension = Some(parse_dimension(&pat.ident, &init.expr)?);
                } else if callee_is(&init.expr, "singleton") {
                    if singleton.is_some() {
                        return Err("only one singleton binding is supported".to_string());
                    }
                    singleton = Some(parse_singleton(&pat.ident, &init.expr)?);
                } else {
                    return Err(format!(
                        "unsupported let binding `{}`: expected range(ctx, ...) or singleton(...)",
                        pat.ident
                    ));
                }
            }
            Stmt::Expr(Expr::If(if_expr), _) => {
                if filter.is_some() {
                    return Err("only one if-guard is supported".to_string());
                }
                filter = Some((*if_expr.cond).clone());
                sum_expr = Some(parse_assign_add_from_block(&if_expr.then_branch)?);
            }
            Stmt::Expr(expr, _) => {
                if sum_expr.is_none() {
                    sum_expr = Some(parse_assign_add(expr)?);
                } else {
                    return Err("unsupported statement in mvar function body".to_string());
                }
            }
            _ => return Err("unsupported statement in mvar function body".to_string()),
        }
    }

    let dimension = dimension.ok_or_else(|| {
        "mvar function must declare exactly one dimensional binding via range(ctx, ...)".to_string()
    })?;
    let singleton = singleton.ok_or_else(|| {
        "mvar function must declare exactly one singleton binding via singleton(...)".to_string()
    })?;

    let return_ident = parse_return_ident(&return_expr)?;
    if return_ident != singleton.name {
        return Err("mvar function must return the singleton binding".to_string());
    }

    if filter.is_some() {
        if !expr_references_ident(filter.as_ref().unwrap(), &dimension.name) {
            return Err("if-guard must reference the dimensional binding".to_string());
        }
    }

    let sum_expr = sum_expr.unwrap_or_else(|| {
        Expr::Path(syn::ExprPath {
            attrs: Vec::new(),
            qself: None,
            path: syn::Path::from(dimension.name.clone()),
        })
    });

    if !expr_references_ident(&sum_expr, &dimension.name) {
        return Err("singleton accumulation must reference the dimensional binding".to_string());
    }

    Ok(MvarProgram {
        ctx_name: ctx_name.clone(),
        dimension,
        singleton,
        filter,
        sum_expr,
        return_ident,
    })
}

fn split_tail_return(stmts: &[Stmt]) -> Result<(Vec<&Stmt>, Expr), String> {
    if stmts.is_empty() {
        return Err("mvar function body must not be empty".to_string());
    }

    match stmts.last() {
        Some(Stmt::Expr(expr, None)) => {
            let body = stmts[..stmts.len() - 1].iter().collect();
            Ok((body, (*expr).clone()))
        }
        _ => Err("mvar function must end with a return expression (no trailing semicolon)".to_string()),
    }
}

fn parse_dimension(name: &syn::Ident, expr: &Expr) -> Result<Dimension, String> {
    let Expr::Call(call) = expr else {
        return Err("dimensional binding must be a function call".to_string());
    };

    let Expr::Path(callee_path) = call.func.as_ref() else {
        return Err(
            "dimensional constructor must be called via a plain path, e.g. `range(ctx, ...)`"
                .to_string(),
        );
    };

    if call.args.is_empty() {
        return Err("dimensional constructor must take ctx as its first argument".to_string());
    }

    Ok(Dimension {
        name: name.clone(),
        callee: callee_path.path.clone(),
        args: call.args.clone(),
    })
}

fn parse_singleton(name: &syn::Ident, expr: &Expr) -> Result<Singleton, String> {
    let Expr::Call(call) = expr else {
        return Err("singleton binding must be a singleton(...) call".to_string());
    };

    if call.args.len() != 1 {
        return Err("singleton(...) requires exactly one argument".to_string());
    }

    Ok(Singleton {
        name: name.clone(),
        init: call.args[0].clone(),
    })
}

fn parse_assign_add_from_block(block: &Block) -> Result<Expr, String> {
    if block.stmts.len() != 1 {
        return Err("if-guard body must contain a single statement".to_string());
    }

    match &block.stmts[0] {
        Stmt::Expr(expr, _) => parse_assign_add(expr),
        _ => Err("if-guard body must be an assignment".to_string()),
    }
}

fn parse_assign_add(expr: &Expr) -> Result<Expr, String> {
    let Expr::Binary(bin) = expr else {
        return Err("expected singleton += <expr> accumulation".to_string());
    };

    if !matches!(bin.op, BinOp::AddAssign(_)) {
        return Err("only += accumulation is supported for singletons".to_string());
    }

    Ok((*bin.right).clone())
}

fn parse_return_ident(expr: &Expr) -> Result<syn::Ident, String> {
    let Expr::Path(path) = expr else {
        return Err("mvar function must return a simple identifier".to_string());
    };

    let Some(segment) = path.path.get_ident() else {
        return Err("mvar function must return a simple identifier".to_string());
    };

    Ok(segment.clone())
}

fn is_ctx_first_call(expr: &Expr, ctx_name: &syn::Ident) -> bool {
    let Expr::Call(call) = expr else {
        return false;
    };

    call.args
        .first()
        .and_then(|arg| match arg {
            Expr::Path(path) => path.path.get_ident(),
            _ => None,
        })
        .is_some_and(|ident| ident == ctx_name)
}

fn callee_is(expr: &Expr, name: &str) -> bool {
    let Expr::Call(call) = expr else {
        return false;
    };

    match &*call.func {
        Expr::Path(path) => path
            .path
            .segments
            .last()
            .is_some_and(|seg| seg.ident == name),
        _ => false,
    }
}

fn expr_references_ident(expr: &Expr, ident: &syn::Ident) -> bool {
    match expr {
        Expr::Path(path) => path.path.get_ident() == Some(ident),
        Expr::Binary(bin) => {
            expr_references_ident(&bin.left, ident) || expr_references_ident(&bin.right, ident)
        }
        Expr::Unary(unary) => expr_references_ident(&unary.expr, ident),
        Expr::Paren(paren) => expr_references_ident(&paren.expr, ident),
        Expr::Group(group) => expr_references_ident(&group.expr, ident),
        _ => false,
    }
}

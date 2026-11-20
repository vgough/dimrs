mod program;

pub use program::{
    BindPat, Dimension, MvarProgram, ProgramKind, ScopedReduction, Singleton, SingletonAssign,
    StreamId, StreamOp,
};

use syn::{BinOp, Block, Expr, ItemFn, Pat, Stmt};

/// Active stream tracked during block analysis.
struct ActiveStream {
    id: StreamId,
    pat: BindPat,
}

/// Analyzes an `#[mvar]` / `#[mvar_entry]` function body into a supported-program IR.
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

    let mut next_stream_id: usize = 0;
    let mut active_streams: Vec<ActiveStream> = Vec::new();
    let mut ops: Vec<StreamOp> = Vec::new();
    let mut scoped_decl: Option<(syn::Ident, syn::Ident, Expr)> = None;
    let mut scoped_filter: Option<Expr> = None;
    let mut scoped_add_expr: Option<Expr> = None;
    let mut singletons: Vec<Singleton> = Vec::new();
    let mut singleton_if: Option<syn::ExprIf> = None;
    let mut sum_expr: Option<Expr> = None;
    let mut push_expr: Option<Expr> = None;
    let mut effects: Vec<Expr> = Vec::new();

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
                    if scoped_decl.is_some()
                        || !singletons.is_empty()
                        || sum_expr.is_some()
                        || push_expr.is_some()
                    {
                        return Err(
                            "dimensional binding must appear before reduction statements"
                                .to_string(),
                        );
                    }
                    flush_effects_as_inspect(&mut effects, &active_streams, &mut ops)?;
                    let parsed = parse_dimension(&pat.ident, &init.expr)?;
                    let non_ctx_args: Vec<Expr> = parsed.args.iter().skip(1).cloned().collect();
                    let ref_streams = referenced_streams_in_slice(&non_ctx_args, &active_streams);

                    match ref_streams.as_slice() {
                        [] => {
                            let id = StreamId(next_stream_id);
                            next_stream_id += 1;
                            let name = parsed.name.clone();
                            ops.push(StreamOp::Source { id, dim: parsed });
                            active_streams.push(ActiveStream {
                                id,
                                pat: BindPat::Ident(name),
                            });
                        }
                        [stream_id] => {
                            let stream = active_streams
                                .iter_mut()
                                .find(|s| s.id == *stream_id)
                                .expect("referenced stream must be active");
                            let input_pat = stream.pat.clone();
                            ops.push(StreamOp::FlatMap {
                                stream: *stream_id,
                                input_pat,
                                output_name: parsed.name.clone(),
                                callee: parsed.callee,
                                non_ctx_args,
                            });
                            stream.pat = BindPat::Ident(parsed.name);
                        }
                        _ => {
                            return Err(
                                "chained generator call cannot reference multiple unjoined dimensions; join them via select(...) first"
                                    .to_string(),
                            );
                        }
                    }
                } else if callee_is(&init.expr, "scoped") {
                    if !singletons.is_empty() {
                        return Err(
                            "scoped(...) binding must appear before singleton(...)"
                                .to_string(),
                        );
                    }
                    if scoped_decl.is_some() {
                        return Err("only one scoped(...) binding is supported".to_string());
                    }
                    if active_streams.is_empty() {
                        return Err(
                            "scoped(...) binding must appear after a dimensional binding"
                                .to_string(),
                        );
                    }
                    if active_streams.len() > 1 {
                        return Err(
                            "independent dimensional bindings must be joined via select(lhs == rhs) before scoped(...)"
                                .to_string(),
                        );
                    }
                    flush_effects_as_inspect(&mut effects, &active_streams, &mut ops)?;
                    let active_pat = &active_streams[0].pat;
                    let (basis, init_expr) = parse_scoped(&init.expr)?;
                    if !active_pat.contains(&basis) {
                        return Err(format!(
                            "scoped(...) basis `{basis}` must match an active dimensional binding"
                        ));
                    }
                    scoped_decl = Some((pat.ident.clone(), basis, init_expr));
                } else if callee_is(&init.expr, "singleton") {
                    if singleton_if.is_some() || sum_expr.is_some() || push_expr.is_some() {
                        return Err(
                            "singleton(...) bindings must appear before singleton accumulation"
                                .to_string(),
                        );
                    }
                    flush_effects_as_inspect(&mut effects, &active_streams, &mut ops)?;
                    singletons.push(parse_singleton(&pat.ident, &init.expr)?);
                } else if !active_streams.is_empty()
                    && scoped_decl.is_none()
                    && singletons.is_empty()
                    && sum_expr.is_none()
                    && push_expr.is_none()
                {
                    flush_effects_as_inspect(&mut effects, &active_streams, &mut ops)?;
                    let ref_streams = referenced_streams(&init.expr, &active_streams);
                    match ref_streams.as_slice() {
                        [stream_id] => {
                            let stream = active_streams
                                .iter_mut()
                                .find(|s| s.id == *stream_id)
                                .expect("referenced stream must be active");
                            let input_pat = stream.pat.clone();
                            ops.push(StreamOp::Map {
                                stream: *stream_id,
                                input_pat,
                                output_name: pat.ident.clone(),
                                expr: (*init.expr).clone(),
                            });
                            stream.pat = BindPat::Ident(pat.ident.clone());
                        }
                        [] => {
                            return Err(format!(
                                "unsupported let binding `{}`: expected a generator(ctx, ...), derived dimensional expression, scoped(...), or singleton(...)",
                                pat.ident
                            ));
                        }
                        _ => {
                            return Err(format!(
                                "derived dimensional binding `{}` cannot reference multiple unjoined dimensions; join them via select(...) first",
                                pat.ident
                            ));
                        }
                    }
                } else {
                    return Err(format!(
                        "unsupported let binding `{}`: expected a generator(ctx, ...) or singleton(...)",
                        pat.ident
                    ));
                }
            }
            Stmt::Expr(Expr::If(if_expr), _) => {
                if !effects.is_empty() {
                    return Err(
                        "cannot mix foreach side-effects with conditional reduction".to_string(),
                    );
                }
                if let Some((scoped_name, _, _)) = &scoped_decl {
                    if singletons.is_empty() {
                        if scoped_filter.is_some() || scoped_add_expr.is_some() {
                            return Err(
                                "only one accumulation statement is supported for scoped(...)"
                                    .to_string(),
                            );
                        }
                        scoped_filter = Some((*if_expr.cond).clone());
                        scoped_add_expr = Some(parse_assign_add_target_from_block(
                            &if_expr.then_branch,
                            scoped_name,
                        )?);
                        continue;
                    }
                }
                if singletons.is_empty() {
                    return Err(
                        "if-guards are only supported with scoped or singleton reduction"
                            .to_string(),
                    );
                }
                if singleton_if.is_some() || sum_expr.is_some() || push_expr.is_some() {
                    return Err("only one singleton if-guard is supported".to_string());
                }
                singleton_if = Some(if_expr.clone());
            }
            Stmt::Expr(expr, _) => {
                if callee_is(expr, "select") {
                    if scoped_decl.is_some()
                        || !singletons.is_empty()
                        || sum_expr.is_some()
                        || push_expr.is_some()
                    {
                        return Err(
                            "select(...) must appear before reduction statements"
                                .to_string(),
                        );
                    }
                    flush_effects_as_inspect(&mut effects, &active_streams, &mut ops)?;
                    let cond = parse_select(expr)?;
                    apply_select(&cond, &mut active_streams, &mut ops, &mut next_stream_id)?;
                    continue;
                }
                if let Some((scoped_name, _, _)) = &scoped_decl {
                    if singletons.is_empty() {
                        if scoped_add_expr.is_none() {
                            scoped_add_expr = Some(parse_assign_add_target(expr, scoped_name)?);
                            continue;
                        } else {
                            return Err(
                                "only one accumulation statement is supported for scoped(...)"
                                    .to_string(),
                            );
                        }
                    }
                }
                if !singletons.is_empty()
                    || singleton_if.is_some()
                    || sum_expr.is_some()
                    || push_expr.is_some()
                {
                    if singletons.len() == 1
                        && sum_expr.is_none()
                        && push_expr.is_none()
                        && singleton_if.is_none()
                    {
                        if let Ok(pushed) = parse_push(expr, &singletons[0].name) {
                            push_expr = Some(pushed);
                        } else {
                            sum_expr = Some(parse_assign_add(expr)?);
                        }
                    } else {
                        return Err("unsupported statement in mvar function body".to_string());
                    }
                } else if matches!(expr, Expr::Binary(bin) if matches!(bin.op, BinOp::AddAssign(_)))
                {
                    return Err(
                        "+= accumulation requires a scoped(...) or singleton(...) binding"
                            .to_string(),
                    );
                } else {
                    effects.push((*expr).clone());
                }
            }
            Stmt::Macro(mac) => {
                if scoped_decl.is_some()
                    || !singletons.is_empty()
                    || singleton_if.is_some()
                    || sum_expr.is_some()
                    || push_expr.is_some()
                {
                    return Err(
                        "cannot mix foreach side-effects with scoped or singleton reduction"
                            .to_string(),
                    );
                }
                // Re-wrap as an expression so synthesis can emit `#effect;` uniformly.
                effects.push(Expr::Macro(syn::ExprMacro {
                    attrs: mac.attrs.clone(),
                    mac: mac.mac.clone(),
                }));
            }
            _ => return Err("unsupported statement in mvar function body".to_string()),
        }
    }

    if active_streams.is_empty() {
        return Err(
            "mvar function must declare at least one dimensional binding via a generator(ctx, ...)"
                .to_string(),
        );
    }
    if active_streams.len() > 1 {
        return Err(
            "independent dimensional bindings must be joined via select(lhs == rhs) before reduction or side-effects"
                .to_string(),
        );
    }

    let final_active = active_streams.into_iter().next().unwrap();
    let final_stream = final_active.id;
    let final_pat = final_active.pat;

    let scoped = if let Some((name, basis, init)) = scoped_decl {
        let add_expr = scoped_add_expr
            .ok_or_else(|| format!("scoped binding `{name}` must be accumulated via +="))?;
        if let Some(pred) = &scoped_filter {
            if !expr_references_pat(pred, &final_pat) {
                return Err("scoped if-guard must reference an active dimensional binding".to_string());
            }
        }
        Some(ScopedReduction {
            name,
            basis,
            init,
            filter: scoped_filter,
            add_expr,
        })
    } else {
        None
    };

    let kind = if !singletons.is_empty() {
        if !effects.is_empty() {
            return Err("cannot mix foreach side-effects with singleton reduction".to_string());
        }

        // Check whether this is a single-singleton `.push(...)` collect, a
        // single-singleton `+=` sum, or a conditional `=` reduction.
        let is_collect = singletons.len() == 1
            && (push_expr.is_some()
                || matches!(
                    &singleton_if,
                    Some(if_expr)
                        if parse_push_from_block(&if_expr.then_branch, &singletons[0].name).is_ok()
                ));
        let is_sum = singletons.len() == 1
            && !is_collect
            && match &singleton_if {
                None => true,
                Some(if_expr) => parse_assign_add_from_block(&if_expr.then_branch).is_ok(),
            };

        if is_collect || is_sum {
            let singleton = singletons.into_iter().next().unwrap();
            let return_ident = parse_return_ident(&return_expr)?;
            if return_ident != singleton.name {
                return Err(
                    "mvar function must return the singleton binding (or Ok(<singleton>))"
                        .to_string(),
                );
            }

            let filter = if let Some(if_expr) = &singleton_if {
                if if_expr.else_branch.is_some() {
                    return Err(
                        "if-guard in singleton reduction cannot have an else branch".to_string(),
                    );
                }
                let pred = (*if_expr.cond).clone();
                let refs_dim = expr_references_pat(&pred, &final_pat)
                    || scoped
                        .as_ref()
                        .is_some_and(|s| expr_references_ident(&pred, &s.name));
                if !refs_dim {
                    return Err("if-guard must reference the dimensional binding".to_string());
                }
                Some(pred)
            } else {
                None
            };

            if is_collect {
                let push_expr = if let Some(if_expr) = &singleton_if {
                    parse_push_from_block(&if_expr.then_branch, &singleton.name)?
                } else {
                    push_expr.expect("checked is_collect")
                };

                ProgramKind::Collect {
                    singleton,
                    filter,
                    push_expr,
                    return_ident,
                }
            } else {
                let sum_expr = if let Some(if_expr) = &singleton_if {
                    parse_assign_add_from_block(&if_expr.then_branch)?
                } else if let Some(expr) = sum_expr {
                    expr
                } else if let BindPat::Ident(dim) = &final_pat {
                    Expr::Path(syn::ExprPath {
                        attrs: Vec::new(),
                        qself: None,
                        path: syn::Path::from(dim.clone()),
                    })
                } else {
                    return Err(
                        "joined dimensions require an explicit `+= <expr>` accumulation"
                            .to_string(),
                    );
                };

                ProgramKind::Sum {
                    singleton,
                    filter,
                    sum_expr,
                    return_ident,
                }
            }
        } else {
            let if_expr = singleton_if.ok_or_else(|| {
                "multiple singletons require an `if <cond> { ... }` reduction block".to_string()
            })?;
            let assignments = parse_singleton_assignments(&if_expr.then_branch, &singletons)?;
            let return_idents = parse_return_idents(&return_expr)?;
            if return_idents.len() != singletons.len()
                || return_idents
                    .iter()
                    .zip(&singletons)
                    .any(|(ret, s)| ret != &s.name)
            {
                return Err(
                    "mvar function return expression must match the declared singleton bindings"
                        .to_string(),
                );
            }

            ProgramKind::ConditionalReduce {
                singletons,
                cond: (*if_expr.cond).clone(),
                assignments,
                return_idents,
            }
        }
    } else {
        if scoped.is_some() {
            return Err(
                "scoped(...) reduction must be reduced into a singleton before returning"
                    .to_string(),
            );
        }
        if effects.is_empty() {
            return Err(
                "foreach-style mvar function must contain at least one statement using the dimensional binding"
                    .to_string(),
            );
        }
        for effect in &effects {
            if !expr_references_pat(effect, &final_pat) {
                return Err(
                    "foreach side-effect must reference the dimensional binding".to_string(),
                );
            }
        }
        ProgramKind::Foreach {
            effects,
            return_expr,
        }
    };

    Ok(MvarProgram {
        ctx_name: ctx_name.clone(),
        ops,
        final_stream,
        final_pat,
        scoped,
        kind,
    })
}

fn parse_select(expr: &Expr) -> Result<Expr, String> {
    let Expr::Call(call) = expr else {
        return Err("select must be a function call `select(<cond>)`".to_string());
    };
    if call.args.len() != 1 {
        return Err("select(...) requires exactly one boolean argument".to_string());
    }
    Ok(call.args[0].clone())
}

fn strip_parens(mut expr: &Expr) -> &Expr {
    loop {
        match expr {
            Expr::Paren(p) => expr = &p.expr,
            Expr::Group(g) => expr = &g.expr,
            _ => return expr,
        }
    }
}

fn split_conjunction(expr: &Expr, out: &mut Vec<Expr>) {
    match strip_parens(expr) {
        Expr::Binary(bin) if matches!(bin.op, BinOp::And(_)) => {
            split_conjunction(&bin.left, out);
            split_conjunction(&bin.right, out);
        }
        other => out.push(other.clone()),
    }
}

fn apply_select(
    cond: &Expr,
    active_streams: &mut Vec<ActiveStream>,
    ops: &mut Vec<StreamOp>,
    next_stream_id: &mut usize,
) -> Result<(), String> {
    if active_streams.is_empty() {
        return Err("select(...) must appear after a dimensional binding".to_string());
    }

    let mut pending = Vec::new();
    split_conjunction(cond, &mut pending);

    while !pending.is_empty() {
        let mut next_pending = Vec::new();
        let mut progressed = false;

        for clause in pending {
            let stripped = strip_parens(&clause);
            if let Expr::Binary(bin) = stripped {
                if matches!(bin.op, BinOp::Eq(_)) {
                    let left_refs = referenced_streams(&bin.left, active_streams);
                    let right_refs = referenced_streams(&bin.right, active_streams);
                    if left_refs.len() == 1
                        && right_refs.len() == 1
                        && left_refs[0] != right_refs[0]
                    {
                        let left_id = left_refs[0];
                        let right_id = right_refs[0];
                        let left_idx = active_streams
                            .iter()
                            .position(|s| s.id == left_id)
                            .expect("left stream active");
                        let left_stream = active_streams.remove(left_idx);
                        let right_idx = active_streams
                            .iter()
                            .position(|s| s.id == right_id)
                            .expect("right stream active");
                        let right_stream = active_streams.remove(right_idx);

                        let out_id = StreamId(*next_stream_id);
                        *next_stream_id += 1;

                        ops.push(StreamOp::JoinInner {
                            out_id,
                            left: left_stream.id,
                            left_pat: left_stream.pat.clone(),
                            left_key: (*bin.left).clone(),
                            right: right_stream.id,
                            right_pat: right_stream.pat.clone(),
                            right_key: (*bin.right).clone(),
                        });
                        active_streams.push(ActiveStream {
                            id: out_id,
                            pat: BindPat::Pair(
                                Box::new(left_stream.pat),
                                Box::new(right_stream.pat),
                            ),
                        });
                        progressed = true;
                        continue;
                    }
                }
            }

            let refs = referenced_streams(&clause, active_streams);
            if refs.len() == 1 {
                let stream_id = refs[0];
                let stream = active_streams
                    .iter()
                    .find(|s| s.id == stream_id)
                    .expect("referenced stream active");
                ops.push(StreamOp::Filter {
                    stream: stream_id,
                    input_pat: stream.pat.clone(),
                    predicate: clause,
                });
                progressed = true;
            } else {
                next_pending.push(clause);
            }
        }

        if !progressed {
            let failed = &next_pending[0];
            let refs = referenced_streams(failed, active_streams);
            if refs.is_empty() {
                return Err(
                    "select(...) condition must reference at least one dimensional binding"
                        .to_string(),
                );
            }
            if let Expr::Binary(bin) = strip_parens(failed) {
                if matches!(bin.op, BinOp::Eq(_)) {
                    return Err(
                        "select(...) join key cannot reference multiple unjoined dimensions; join them in separate select(...) clauses first"
                            .to_string(),
                    );
                }
            }
            return Err(
                "select(...) joining independent dimensions must use equality (lhs == rhs)"
                    .to_string(),
            );
        }

        pending = next_pending;
    }

    Ok(())
}

fn referenced_streams(expr: &Expr, streams: &[ActiveStream]) -> Vec<StreamId> {
    streams
        .iter()
        .filter(|s| expr_references_pat(expr, &s.pat))
        .map(|s| s.id)
        .collect()
}

fn flush_effects_as_inspect(
    effects: &mut Vec<Expr>,
    active_streams: &[ActiveStream],
    ops: &mut Vec<StreamOp>,
) -> Result<(), String> {
    for effect in effects.drain(..) {
        let refs = referenced_streams(&effect, active_streams);
        match refs.as_slice() {
            [stream_id] => {
                let stream = active_streams
                    .iter()
                    .find(|s| s.id == *stream_id)
                    .expect("referenced stream active");
                ops.push(StreamOp::Inspect {
                    stream: *stream_id,
                    input_pat: stream.pat.clone(),
                    effect,
                });
            }
            [] => {
                return Err(
                    "side-effect statement must reference an active dimensional binding"
                        .to_string(),
                );
            }
            _ => {
                return Err(
                    "side-effect statement cannot reference multiple unjoined dimensions; join them via select(...) first"
                        .to_string(),
                );
            }
        }
    }
    Ok(())
}

fn referenced_streams_in_slice(exprs: &[Expr], streams: &[ActiveStream]) -> Vec<StreamId> {
    streams
        .iter()
        .filter(|s| exprs.iter().any(|e| expr_references_pat(e, &s.pat)))
        .map(|s| s.id)
        .collect()
}

fn expr_references_pat(expr: &Expr, pat: &BindPat) -> bool {
    pat.idents()
        .into_iter()
        .any(|id| expr_references_ident(expr, id))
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
        _ => Err(
            "mvar function must end with a return expression (no trailing semicolon)".to_string(),
        ),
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

fn parse_scoped(expr: &Expr) -> Result<(syn::Ident, Expr), String> {
    let Expr::Call(call) = expr else {
        return Err("scoped binding must be a scoped(&basis, init) call".to_string());
    };

    if call.args.len() != 2 {
        return Err("scoped(...) requires exactly two arguments: (&basis, initial)".to_string());
    }

    let basis = match &call.args[0] {
        Expr::Reference(r) => match r.expr.as_ref() {
            Expr::Path(p) => p.path.get_ident().cloned(),
            _ => None,
        },
        Expr::Path(p) => p.path.get_ident().cloned(),
        _ => None,
    }
    .ok_or_else(|| "scoped(...) first argument must be `&<dim>` or `<dim>`".to_string())?;

    Ok((basis, call.args[1].clone()))
}

fn parse_assign_add_target_from_block(
    block: &Block,
    target: &syn::Ident,
) -> Result<Expr, String> {
    if block.stmts.len() != 1 {
        return Err("if-guard body must contain a single statement".to_string());
    }

    match &block.stmts[0] {
        Stmt::Expr(expr, _) => parse_assign_add_target(expr, target),
        _ => Err("if-guard body must be an assignment".to_string()),
    }
}

fn parse_assign_add_target(expr: &Expr, target: &syn::Ident) -> Result<Expr, String> {
    let Expr::Binary(bin) = expr else {
        return Err(format!("expected `{target} += <expr>` accumulation"));
    };

    if !matches!(bin.op, BinOp::AddAssign(_)) {
        return Err(format!("only += accumulation is supported for `{target}`"));
    }

    let lhs_ident = match bin.left.as_ref() {
        Expr::Path(p) => p.path.get_ident(),
        _ => None,
    };
    if lhs_ident != Some(target) {
        return Err(format!("expected accumulation into `{target}`"));
    }

    Ok((*bin.right).clone())
}

fn parse_singleton_assignments(
    block: &Block,
    singletons: &[Singleton],
) -> Result<Vec<SingletonAssign>, String> {
    if block.stmts.is_empty() {
        return Err("conditional singleton reduction body must not be empty".to_string());
    }

    let mut assignments = Vec::with_capacity(block.stmts.len());
    for stmt in &block.stmts {
        let Stmt::Expr(Expr::Assign(assign), _) = stmt else {
            return Err(
                "conditional singleton reduction body must consist of `<singleton> = <expr>;` assignments"
                    .to_string(),
            );
        };
        let Expr::Path(lhs_path) = assign.left.as_ref() else {
            return Err("assignment target must be a singleton identifier".to_string());
        };
        let Some(target) = lhs_path.path.get_ident() else {
            return Err("assignment target must be a simple singleton identifier".to_string());
        };
        if !singletons.iter().any(|s| &s.name == target) {
            return Err(format!(
                "assignment target `{target}` is not a declared singleton"
            ));
        }
        assignments.push(SingletonAssign {
            target: target.clone(),
            value: (*assign.right).clone(),
        });
    }

    Ok(assignments)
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

fn parse_push_from_block(block: &Block, target: &syn::Ident) -> Result<Expr, String> {
    if block.stmts.len() != 1 {
        return Err("if-guard body must contain a single statement".to_string());
    }

    match &block.stmts[0] {
        Stmt::Expr(expr, _) => parse_push(expr, target),
        _ => Err(format!("if-guard body must be `{target}.push(<expr>)`")),
    }
}

fn parse_push(expr: &Expr, target: &syn::Ident) -> Result<Expr, String> {
    let Expr::MethodCall(call) = expr else {
        return Err(format!("expected `{target}.push(<expr>)`"));
    };

    if call.method != "push" || call.args.len() != 1 {
        return Err(format!("expected `{target}.push(<expr>)`"));
    }

    let Expr::Path(recv) = call.receiver.as_ref() else {
        return Err(format!("expected `{target}.push(<expr>)`"));
    };

    if recv.path.get_ident() != Some(target) {
        return Err(format!("expected `{target}.push(<expr>)`"));
    }

    Ok(call.args[0].clone())
}

fn parse_return_ident(expr: &Expr) -> Result<syn::Ident, String> {
    match expr {
        Expr::Path(path) => {
            let Some(segment) = path.path.get_ident() else {
                return Err(
                    "mvar function must return a simple identifier (or Ok(<ident>))".to_string(),
                );
            };
            Ok(segment.clone())
        }
        // `Ok(total)` — required by `#[mvar_entry]` Result returns.
        Expr::Call(call) if callee_is_ok(&call.func) && call.args.len() == 1 => {
            parse_return_ident(&call.args[0])
        }
        _ => Err("mvar function must return a simple identifier (or Ok(<ident>))".to_string()),
    }
}

fn parse_return_idents(expr: &Expr) -> Result<Vec<syn::Ident>, String> {
    match expr {
        Expr::Path(path) => {
            let Some(segment) = path.path.get_ident() else {
                return Err(
                    "mvar function must return singleton identifier(s) (or Ok(...))".to_string(),
                );
            };
            Ok(vec![segment.clone()])
        }
        Expr::Tuple(tuple) => tuple
            .elems
            .iter()
            .map(|elem| match elem {
                Expr::Path(p) => p.path.get_ident().cloned().ok_or_else(|| {
                    "tuple return elements must be simple singleton identifiers".to_string()
                }),
                _ => Err("tuple return elements must be simple singleton identifiers".to_string()),
            })
            .collect(),
        Expr::Call(call) if callee_is_ok(&call.func) && call.args.len() == 1 => {
            parse_return_idents(&call.args[0])
        }
        _ => Err("mvar function must return singleton identifier(s) (or Ok(...))".to_string()),
    }
}

fn callee_is_ok(func: &Expr) -> bool {
    match func {
        Expr::Path(path) => path
            .path
            .segments
            .last()
            .is_some_and(|seg| seg.ident == "Ok"),
        _ => false,
    }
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
        Expr::Macro(mac) => tokens_reference_ident(&mac.mac.tokens, ident),
        Expr::Call(call) => {
            expr_references_ident(&call.func, ident)
                || call.args.iter().any(|arg| expr_references_ident(arg, ident))
        }
        Expr::MethodCall(call) => {
            expr_references_ident(&call.receiver, ident)
                || call.args.iter().any(|arg| expr_references_ident(arg, ident))
        }
        Expr::Field(field) => expr_references_ident(&field.base, ident),
        Expr::Index(index) => {
            expr_references_ident(&index.expr, ident)
                || expr_references_ident(&index.index, ident)
        }
        Expr::Reference(r) => expr_references_ident(&r.expr, ident),
        Expr::Try(t) => expr_references_ident(&t.expr, ident),
        Expr::Await(a) => expr_references_ident(&a.base, ident),
        Expr::Cast(c) => expr_references_ident(&c.expr, ident),
        Expr::Tuple(t) => t.elems.iter().any(|e| expr_references_ident(e, ident)),
        Expr::Array(a) => a.elems.iter().any(|e| expr_references_ident(e, ident)),
        Expr::Repeat(r) => {
            expr_references_ident(&r.expr, ident) || expr_references_ident(&r.len, ident)
        }
        Expr::Assign(a) => {
            expr_references_ident(&a.left, ident) || expr_references_ident(&a.right, ident)
        }
        Expr::Range(r) => {
            r.start
                .as_ref()
                .is_some_and(|e| expr_references_ident(e, ident))
                || r.end
                    .as_ref()
                    .is_some_and(|e| expr_references_ident(e, ident))
        }
        Expr::If(i) => {
            expr_references_ident(&i.cond, ident)
                || block_references_ident(&i.then_branch, ident)
                || i.else_branch
                    .as_ref()
                    .is_some_and(|(_, e)| expr_references_ident(e, ident))
        }
        Expr::Block(b) => block_references_ident(&b.block, ident),
        Expr::Closure(c) => {
            let shadowed = c.inputs.iter().any(|p| pat_binds_ident(p, ident));
            !shadowed && expr_references_ident(&c.body, ident)
        }
        Expr::Struct(s) => {
            s.fields
                .iter()
                .any(|f| expr_references_ident(&f.expr, ident))
                || s.rest
                    .as_ref()
                    .is_some_and(|r| expr_references_ident(r, ident))
        }
        Expr::Match(m) => {
            expr_references_ident(&m.expr, ident)
                || m.arms.iter().any(|arm| {
                    let shadowed = pat_binds_ident(&arm.pat, ident);
                    !shadowed
                        && (arm
                            .guard
                            .as_ref()
                            .is_some_and(|(_, g)| expr_references_ident(g, ident))
                            || expr_references_ident(&arm.body, ident))
                })
        }
        Expr::Lit(_) => false,
        _ => {
            // Conservative: treat unrecognized expression forms as referencing
            // the dimension so we don't reject valid side-effects.
            true
        }
    }
}

fn pat_binds_ident(pat: &Pat, ident: &syn::Ident) -> bool {
    match pat {
        Pat::Ident(p) => &p.ident == ident,
        Pat::Tuple(t) => t.elems.iter().any(|e| pat_binds_ident(e, ident)),
        Pat::Reference(r) => pat_binds_ident(&r.pat, ident),
        Pat::Type(t) => pat_binds_ident(&t.pat, ident),
        Pat::Paren(p) => pat_binds_ident(&p.pat, ident),
        _ => false,
    }
}

fn block_references_ident(block: &Block, ident: &syn::Ident) -> bool {
    block.stmts.iter().any(|stmt| match stmt {
        Stmt::Expr(expr, _) => expr_references_ident(expr, ident),
        Stmt::Local(local) => local
            .init
            .as_ref()
            .is_some_and(|init| expr_references_ident(&init.expr, ident)),
        Stmt::Macro(mac) => tokens_reference_ident(&mac.mac.tokens, ident),
        _ => false,
    })
}

fn tokens_reference_ident(tokens: &proc_macro2::TokenStream, ident: &syn::Ident) -> bool {
    tokens.clone().into_iter().any(|tree| match tree {
        proc_macro2::TokenTree::Ident(id) => &id == ident,
        proc_macro2::TokenTree::Group(group) => tokens_reference_ident(&group.stream(), ident),
        proc_macro2::TokenTree::Literal(lit) => {
            // Format-arg capture embeds the name inside the string, e.g. `"i = {i}"`.
            let text = lit.to_string();
            let plain = format!("{{{ident}}}");
            let with_fmt = format!("{{{ident}:");
            text.contains(&plain) || text.contains(&with_fmt)
        }
        _ => false,
    })
}

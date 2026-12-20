mod program;

pub use program::{
    BindPat, Dimension, JoinKind, KeyedReduction, MvarProgram, ProgramKind, ReduceAssign,
    ReduceBinding, StreamId, StreamOp,
};

use syn::{BinOp, Block, Expr, ItemFn, Pat, Stmt};

/// Active stream tracked during block analysis.
struct ActiveStream {
    id: StreamId,
    pat: BindPat,
}

/// Analyzes an `#[mvar]` / `#[mvar_entry]` function body into a supported-program IR.
pub fn analyze(input: &ItemFn) -> Result<MvarProgram, String> {
    let ctx_name = extract_ctx_name(&input.sig)?;
    analyze_block(&ctx_name, &input.block)
}

fn extract_ctx_name(sig: &syn::Signature) -> Result<syn::Ident, String> {
    let mut ctx_name: Option<syn::Ident> = None;
    for (idx, arg) in sig.inputs.iter().enumerate() {
        match arg {
            syn::FnArg::Receiver(_) => {
                return Err(if idx == 0 {
                    "mvar function must take MvarCtx as its first parameter, not self"
                } else {
                    "mvar function must not take self"
                }
                .to_string());
            }
            syn::FnArg::Typed(pat_type) if idx == 0 => match &*pat_type.pat {
                Pat::Ident(pat) => ctx_name = Some(pat.ident.clone()),
                _ => {
                    return Err(
                        "mvar function ctx parameter must be a simple identifier".to_string()
                    );
                }
            },
            syn::FnArg::Typed(_) => {}
        }
    }
    ctx_name.ok_or_else(|| "mvar function must have at least one parameter".to_string())
}

fn analyze_block(ctx_name: &syn::Ident, block: &Block) -> Result<MvarProgram, String> {
    let (body_stmts, return_expr) = split_tail_return(&block.stmts)?;

    let mut next_stream_id: usize = 0;
    let mut active_streams: Vec<ActiveStream> = Vec::new();
    let mut ops: Vec<StreamOp> = Vec::new();
    let mut keyed_decl: Option<(syn::Ident, syn::Ident, Option<syn::Type>, Option<Expr>)> = None;
    let mut keyed_filter: Option<Expr> = None;
    let mut keyed_add_expr: Option<Expr> = None;
    let mut outer_bindings: Vec<ReduceBinding> = Vec::new();
    let mut outer_if: Option<syn::ExprIf> = None;
    let mut sum_expr: Option<Expr> = None;
    let mut push_expr: Option<Expr> = None;
    let mut effects: Vec<Expr> = Vec::new();
    let mut has_or_default = false;

    for stmt in body_stmts {
        match stmt {
            Stmt::Local(local) => {
                if local
                    .attrs
                    .iter()
                    .any(|attr| attr.path().is_ident("or_default"))
                {
                    return Err(
                        "#[or_default(...)] can only be applied to select(...) statements"
                            .to_string(),
                    );
                }
                let (pat, pat_ty) = match &local.pat {
                    Pat::Ident(pat) => (pat, None),
                    Pat::Type(pat_type) => match pat_type.pat.as_ref() {
                        Pat::Ident(pat) => (pat, Some((*pat_type.ty).clone())),
                        _ => {
                            return Err("mvar let bindings must use simple identifiers".to_string());
                        }
                    },
                    _ => {
                        return Err("mvar let bindings must use simple identifiers".to_string());
                    }
                };

                let reduce_attrs: Vec<&syn::Attribute> = local
                    .attrs
                    .iter()
                    .filter(|attr| attr.path().is_ident("reduce"))
                    .collect();
                let group_by_attrs: Vec<&syn::Attribute> = local
                    .attrs
                    .iter()
                    .filter(|attr| attr.path().is_ident("group_by"))
                    .collect();
                if !reduce_attrs.is_empty() && !group_by_attrs.is_empty() {
                    return Err(
                        "cannot combine #[reduce] and #[group_by(...)] on the same binding"
                            .to_string(),
                    );
                }
                if reduce_attrs.len() > 1 {
                    return Err(format!("duplicate #[reduce] attribute on `{}`", pat.ident));
                }
                if group_by_attrs.len() > 1 {
                    return Err(format!(
                        "duplicate #[group_by(...)] attribute on `{}`",
                        pat.ident
                    ));
                }

                if let Some(reduce_attr) = reduce_attrs.first() {
                    if !matches!(reduce_attr.meta, syn::Meta::Path(_)) {
                        return Err(
                            "#[reduce] does not take arguments; use #[group_by(<dim>)] for a keyed reduction"
                                .to_string(),
                        );
                    }
                    if active_streams.is_empty() {
                        return Err(
                            "#[reduce] binding must appear after a dimensional binding".to_string()
                        );
                    }
                    if active_streams.len() > 1 {
                        return Err(
                            "independent dimensional bindings must be joined via select(lhs == rhs) before #[reduce]"
                                .to_string(),
                        );
                    }
                    if outer_if.is_some() || sum_expr.is_some() || push_expr.is_some() {
                        return Err(
                            "#[reduce] bindings must appear before reduction accumulation"
                                .to_string(),
                        );
                    }
                    let init_expr = match &local.init {
                        Some(init) => {
                            if init.diverge.is_some() {
                                return Err(format!(
                                    "#[reduce] binding `{}` cannot use `let ... else`",
                                    pat.ident
                                ));
                            }
                            Some((*init.expr).clone())
                        }
                        None => None,
                    };
                    flush_effects_as_inspect(&mut effects, &active_streams, &mut ops)?;
                    outer_bindings.push(ReduceBinding {
                        name: pat.ident.clone(),
                        ty: pat_ty,
                        init: init_expr,
                    });
                    continue;
                }

                if let Some(group_by_attr) = group_by_attrs.first() {
                    if active_streams.is_empty() {
                        return Err(
                            "#[group_by(...)] binding must appear after a dimensional binding"
                                .to_string(),
                        );
                    }
                    if active_streams.len() > 1 {
                        return Err(
                            "independent dimensional bindings must be joined via select(lhs == rhs) before #[group_by(...)]"
                                .to_string(),
                        );
                    }
                    let basis = parse_group_by_attr(group_by_attr)?;
                    if !active_streams[0].pat.contains(&basis) {
                        return Err(format!(
                            "#[group_by(...)] key `{basis}` must be an active dimensional binding; use #[reduce] for a global reduction"
                        ));
                    }
                    if !outer_bindings.is_empty() {
                        return Err(
                            "#[group_by(...)] binding must appear before #[reduce]".to_string()
                        );
                    }
                    if keyed_decl.is_some() {
                        return Err("only one #[group_by(...)] binding is supported".to_string());
                    }
                    let init_expr = match &local.init {
                        Some(init) => {
                            if init.diverge.is_some() {
                                return Err(format!(
                                    "#[group_by(...)] binding `{}` cannot use `let ... else`",
                                    pat.ident
                                ));
                            }
                            Some((*init.expr).clone())
                        }
                        None => None,
                    };
                    flush_effects_as_inspect(&mut effects, &active_streams, &mut ops)?;
                    keyed_decl = Some((pat.ident.clone(), basis, pat_ty, init_expr));
                    continue;
                }

                let Some(init) = &local.init else {
                    return Err(format!(
                        "mvar let binding `{}` must have an initializer (or use #[reduce] / #[group_by(...)])",
                        pat.ident
                    ));
                };

                if is_ctx_first_call(&init.expr, ctx_name) {
                    if keyed_decl.is_some()
                        || !outer_bindings.is_empty()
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
                } else if !active_streams.is_empty()
                    && keyed_decl.is_none()
                    && outer_bindings.is_empty()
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
                                "unsupported let binding `{}`: expected a generator(ctx, ...), derived dimensional expression, #[reduce], or #[group_by(...)]",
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
                        "unsupported let binding `{}`: expected a generator(ctx, ...), #[reduce], or #[group_by(...)]",
                        pat.ident
                    ));
                }
            }
            Stmt::Expr(Expr::If(if_expr), _) => {
                if if_expr
                    .attrs
                    .iter()
                    .any(|attr| attr.path().is_ident("or_default"))
                {
                    return Err(
                        "#[or_default(...)] can only be applied to select(...) statements"
                            .to_string(),
                    );
                }
                if if_expr
                    .attrs
                    .iter()
                    .any(|attr| attr.path().is_ident("reduce") || attr.path().is_ident("group_by"))
                {
                    return Err(
                        "#[reduce] and #[group_by(...)] can only be applied to let bindings"
                            .to_string(),
                    );
                }
                if !effects.is_empty() {
                    return Err(
                        "cannot mix foreach side-effects with conditional reduction".to_string()
                    );
                }
                if let Some((keyed_name, _, _, _)) = &keyed_decl {
                    if outer_bindings.is_empty() {
                        if keyed_filter.is_some() || keyed_add_expr.is_some() {
                            return Err(
                                "only one accumulation statement is supported for #[group_by(...)]"
                                    .to_string(),
                            );
                        }
                        if if_expr.else_branch.is_some() {
                            return Err(
                                "if-guard in reduction cannot have an else branch".to_string()
                            );
                        }
                        keyed_filter = Some((*if_expr.cond).clone());
                        keyed_add_expr = Some(parse_assign_add_target_from_block(
                            &if_expr.then_branch,
                            keyed_name,
                        )?);
                        continue;
                    }
                }
                if outer_bindings.is_empty() {
                    return Err("if-guards are only supported with reduction".to_string());
                }
                if outer_if.is_some() || sum_expr.is_some() || push_expr.is_some() {
                    return Err("only one if-guard is supported in #[reduce]".to_string());
                }
                outer_if = Some(if_expr.clone());
            }
            Stmt::Expr(expr, _) => {
                if expr_has_attr(expr, "reduce") || expr_has_attr(expr, "group_by") {
                    return Err(
                        "#[reduce] and #[group_by(...)] can only be applied to let bindings"
                            .to_string(),
                    );
                }
                if callee_is(expr, "select") {
                    if keyed_decl.is_some()
                        || !outer_bindings.is_empty()
                        || sum_expr.is_some()
                        || push_expr.is_some()
                    {
                        return Err(
                            "select(...) must appear before reduction statements".to_string()
                        );
                    }
                    let or_default = match expr {
                        Expr::Call(call) => parse_or_default_attrs(&call.attrs)?,
                        _ => Vec::new(),
                    };
                    if !or_default.is_empty() {
                        has_or_default = true;
                    }
                    flush_effects_as_inspect(&mut effects, &active_streams, &mut ops)?;
                    let cond = parse_select(expr)?;
                    apply_select(
                        &cond,
                        &or_default,
                        &mut active_streams,
                        &mut ops,
                        &mut next_stream_id,
                    )?;
                    continue;
                }
                if expr_has_attr(expr, "or_default") {
                    return Err(
                        "#[or_default(...)] can only be applied to select(...) statements"
                            .to_string(),
                    );
                }
                if let Some((keyed_name, _, _, _)) = &keyed_decl {
                    if outer_bindings.is_empty() {
                        if keyed_add_expr.is_none() {
                            keyed_add_expr = Some(parse_assign_add_target(expr, keyed_name)?);
                            continue;
                        } else {
                            return Err(
                                "only one accumulation statement is supported for #[group_by(...)]"
                                    .to_string(),
                            );
                        }
                    }
                }
                if !outer_bindings.is_empty()
                    || outer_if.is_some()
                    || sum_expr.is_some()
                    || push_expr.is_some()
                {
                    if outer_bindings.len() == 1
                        && sum_expr.is_none()
                        && push_expr.is_none()
                        && outer_if.is_none()
                    {
                        if let Ok(pushed) = parse_push(expr, &outer_bindings[0].name) {
                            push_expr = Some(pushed);
                        } else {
                            sum_expr =
                                Some(parse_assign_add_target(expr, &outer_bindings[0].name)?);
                        }
                    } else {
                        return Err("unsupported statement in mvar function body".to_string());
                    }
                } else if matches!(expr, Expr::Binary(bin) if matches!(bin.op, BinOp::AddAssign(_)))
                {
                    return Err(
                        "+= accumulation requires a #[reduce] or #[group_by(...)] binding"
                            .to_string(),
                    );
                } else {
                    effects.push((*expr).clone());
                }
            }
            Stmt::Macro(mac) => {
                if mac
                    .attrs
                    .iter()
                    .any(|attr| attr.path().is_ident("or_default"))
                {
                    return Err(
                        "#[or_default(...)] can only be applied to select(...) statements"
                            .to_string(),
                    );
                }
                if mac
                    .attrs
                    .iter()
                    .any(|attr| attr.path().is_ident("reduce") || attr.path().is_ident("group_by"))
                {
                    return Err(
                        "#[reduce] and #[group_by(...)] can only be applied to let bindings"
                            .to_string(),
                    );
                }
                if keyed_decl.is_some()
                    || !outer_bindings.is_empty()
                    || outer_if.is_some()
                    || sum_expr.is_some()
                    || push_expr.is_some()
                {
                    return Err("cannot mix foreach side-effects with reduction".to_string());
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

    if expr_has_attr(&return_expr, "or_default") {
        return Err(
            "#[or_default(...)] can only be applied to select(...) statements".to_string(),
        );
    }
    if expr_has_attr(&return_expr, "reduce") || expr_has_attr(&return_expr, "group_by") {
        return Err(
            "#[reduce] and #[group_by(...)] can only be applied to let bindings".to_string(),
        );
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

    let keyed = if let Some((name, basis, ty, init)) = keyed_decl {
        let add_expr = keyed_add_expr
            .ok_or_else(|| format!("#[group_by(...)] binding `{name}` must be accumulated via +="))?;
        if let Some(pred) = &keyed_filter {
            if !expr_references_pat(pred, &final_pat) {
                return Err(
                    "#[group_by(...)] if-guard must reference an active dimensional binding"
                        .to_string(),
                );
            }
        }
        Some(KeyedReduction {
            name,
            basis,
            ty,
            init,
            filter: keyed_filter,
            add_expr,
        })
    } else {
        None
    };

    let kind = if !outer_bindings.is_empty() {
        if !effects.is_empty() {
            return Err("cannot mix foreach side-effects with reduction".to_string());
        }

        // Check whether this is a single-binding `.push(...)` collect, a
        // single-binding `+=` sum, or a conditional `=` reduction.
        let is_collect = outer_bindings.len() == 1
            && (push_expr.is_some()
                || matches!(
                    &outer_if,
                    Some(if_expr)
                        if parse_push_from_block(&if_expr.then_branch, &outer_bindings[0].name).is_ok()
                ));
        let is_sum = outer_bindings.len() == 1
            && !is_collect
            && match &outer_if {
                None => true,
                Some(if_expr) => parse_assign_add_target_from_block(
                    &if_expr.then_branch,
                    &outer_bindings[0].name,
                )
                .is_ok(),
            };

        if is_collect || is_sum {
            let target = outer_bindings.into_iter().next().unwrap();
            let return_ident = parse_return_ident(&return_expr)?;
            if return_ident != target.name {
                return Err(
                    "mvar function must return the #[reduce] binding (or Ok(<binding>))"
                        .to_string(),
                );
            }

            let filter = if let Some(if_expr) = &outer_if {
                if if_expr.else_branch.is_some() {
                    return Err("if-guard in reduction cannot have an else branch".to_string());
                }
                let pred = (*if_expr.cond).clone();
                let refs_dim = expr_references_pat(&pred, &final_pat)
                    || keyed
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
                let push_expr = if let Some(if_expr) = &outer_if {
                    parse_push_from_block(&if_expr.then_branch, &target.name)?
                } else {
                    push_expr.expect("checked is_collect")
                };

                ProgramKind::Collect {
                    target,
                    filter,
                    push_expr,
                    return_ident,
                }
            } else {
                let sum_expr = if let Some(if_expr) = &outer_if {
                    parse_assign_add_target_from_block(&if_expr.then_branch, &target.name)?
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
                    target,
                    filter,
                    sum_expr,
                    return_ident,
                }
            }
        } else {
            let if_expr = outer_if.ok_or_else(|| {
                "multiple #[reduce] bindings require an `if <cond> { ... }` reduction block"
                    .to_string()
            })?;
            if if_expr.else_branch.is_some() {
                return Err("if-guard in reduction cannot have an else branch".to_string());
            }
            let assignments = parse_reduce_assignments(&if_expr.then_branch, &outer_bindings)?;
            let return_idents = parse_return_idents(&return_expr)?;
            if return_idents.len() != outer_bindings.len()
                || return_idents
                    .iter()
                    .zip(&outer_bindings)
                    .any(|(ret, s)| ret != &s.name)
            {
                return Err(
                    "mvar function return expression must match the declared #[reduce] bindings"
                        .to_string(),
                );
            }

            ProgramKind::ConditionalReduce {
                targets: outer_bindings,
                cond: (*if_expr.cond).clone(),
                assignments,
                return_idents,
            }
        }
    } else {
        if keyed.is_some() {
            return Err(
                "#[group_by(...)] reduction must be reduced to a #[reduce] binding before returning"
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
                    "foreach side-effect must reference the dimensional binding".to_string()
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
        keyed,
        has_or_default,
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

/// Parses `#[or_default(var1, var2, ...)]` attributes on a `select(...)` statement.
pub(crate) fn parse_or_default_attrs(attrs: &[syn::Attribute]) -> Result<Vec<syn::Ident>, String> {
    let matching: Vec<&syn::Attribute> = attrs
        .iter()
        .filter(|attr| attr.path().is_ident("or_default"))
        .collect();
    if matching.is_empty() {
        return Ok(Vec::new());
    }
    if matching.len() > 1 {
        return Err("duplicate #[or_default(...)] attribute on select(...)".to_string());
    }
    let attr = matching[0];
    if matches!(attr.meta, syn::Meta::Path(_)) {
        return Err(
            "#[or_default(...)] requires one or more variable names, e.g. #[or_default(order)]"
                .to_string(),
        );
    }
    let args = attr
        .parse_args_with(
            syn::punctuated::Punctuated::<syn::Ident, syn::Token![,]>::parse_terminated,
        )
        .map_err(|_| {
            "#[or_default(...)] expects one or more variable identifiers, e.g. #[or_default(order)] or #[or_default(user, order)]"
                .to_string()
        })?;
    if args.is_empty() {
        return Err(
            "#[or_default()] requires at least one variable name, e.g. #[or_default(order)]"
                .to_string(),
        );
    }
    let mut idents: Vec<syn::Ident> = Vec::with_capacity(args.len());
    for ident in args {
        if idents.contains(&ident) {
            return Err(format!(
                "duplicate variable `{ident}` in #[or_default(...)]"
            ));
        }
        idents.push(ident);
    }
    Ok(idents)
}

fn expr_has_attr(expr: &Expr, name: &str) -> bool {
    let attrs: &[syn::Attribute] = match expr {
        Expr::Array(e) => &e.attrs,
        Expr::Assign(e) => &e.attrs,
        Expr::Async(e) => &e.attrs,
        Expr::Await(e) => &e.attrs,
        Expr::Binary(e) => &e.attrs,
        Expr::Block(e) => &e.attrs,
        Expr::Break(e) => &e.attrs,
        Expr::Call(e) => &e.attrs,
        Expr::Cast(e) => &e.attrs,
        Expr::Closure(e) => &e.attrs,
        Expr::Const(e) => &e.attrs,
        Expr::Continue(e) => &e.attrs,
        Expr::Field(e) => &e.attrs,
        Expr::ForLoop(e) => &e.attrs,
        Expr::Group(e) => &e.attrs,
        Expr::If(e) => &e.attrs,
        Expr::Index(e) => &e.attrs,
        Expr::Infer(e) => &e.attrs,
        Expr::Let(e) => &e.attrs,
        Expr::Lit(e) => &e.attrs,
        Expr::Loop(e) => &e.attrs,
        Expr::Macro(e) => &e.attrs,
        Expr::Match(e) => &e.attrs,
        Expr::MethodCall(e) => &e.attrs,
        Expr::Paren(e) => &e.attrs,
        Expr::Path(e) => &e.attrs,
        Expr::Range(e) => &e.attrs,
        Expr::Reference(e) => &e.attrs,
        Expr::Repeat(e) => &e.attrs,
        Expr::Return(e) => &e.attrs,
        Expr::Struct(e) => &e.attrs,
        Expr::Try(e) => &e.attrs,
        Expr::TryBlock(e) => &e.attrs,
        Expr::Tuple(e) => &e.attrs,
        Expr::Unary(e) => &e.attrs,
        Expr::Unsafe(e) => &e.attrs,
        Expr::While(e) => &e.attrs,
        Expr::Yield(e) => &e.attrs,
        _ => &[],
    };
    attrs.iter().any(|attr| attr.path().is_ident(name))
}

fn apply_select(
    cond: &Expr,
    or_default: &[syn::Ident],
    active_streams: &mut Vec<ActiveStream>,
    ops: &mut Vec<StreamOp>,
    next_stream_id: &mut usize,
) -> Result<(), String> {
    if active_streams.is_empty() {
        return Err("select(...) must appear after a dimensional binding".to_string());
    }

    if !or_default.is_empty() {
        return apply_or_default_select(cond, or_default, active_streams, ops, next_stream_id);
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

                        ops.push(StreamOp::Join {
                            kind: JoinKind::Inner,
                            out_id,
                            left: left_stream.id,
                            left_pat: left_stream.pat.clone(),
                            left_keys: vec![(*bin.left).clone()],
                            right: right_stream.id,
                            right_pat: right_stream.pat.clone(),
                            right_keys: vec![(*bin.right).clone()],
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

fn apply_or_default_select(
    cond: &Expr,
    or_default: &[syn::Ident],
    active_streams: &mut Vec<ActiveStream>,
    ops: &mut Vec<StreamOp>,
    next_stream_id: &mut usize,
) -> Result<(), String> {
    for id in or_default {
        if !active_streams.iter().any(|s| s.pat.contains(id)) {
            return Err(format!(
                "#[or_default(...)] variable `{id}` is not an active dimensional binding"
            ));
        }
    }

    let mut pending = Vec::new();
    split_conjunction(cond, &mut pending);

    for clause in &pending {
        if !matches!(strip_parens(clause), Expr::Binary(bin) if matches!(bin.op, BinOp::Eq(_))) {
            return Err(
                "#[or_default(...)] select(...) only supports equality join clauses (lhs == rhs); move filter predicates to a separate select(...)"
                    .to_string(),
            );
        }
    }

    let mut used_defaults: Vec<syn::Ident> = Vec::new();
    let mut partial_hints: Vec<(syn::Ident, Vec<syn::Ident>)> = Vec::new();

    while !pending.is_empty() {
        let mut chosen: Option<(StreamId, StreamId)> = None;
        for clause in &pending {
            if let Expr::Binary(bin) = strip_parens(clause) {
                if matches!(bin.op, BinOp::Eq(_)) {
                    let left_refs = referenced_streams(&bin.left, active_streams);
                    let right_refs = referenced_streams(&bin.right, active_streams);
                    if left_refs.len() == 1
                        && right_refs.len() == 1
                        && left_refs[0] != right_refs[0]
                    {
                        chosen = Some((left_refs[0], right_refs[0]));
                        break;
                    }
                }
            }
        }

        let Some((left_id, right_id)) = chosen else {
            let failed = &pending[0];
            let refs = referenced_streams(failed, active_streams);
            if refs.is_empty() {
                return Err(
                    "select(...) condition must reference at least one dimensional binding"
                        .to_string(),
                );
            }
            if refs.len() == 1 {
                return Err(
                    "#[or_default(...)] select(...) only supports equality joins between distinct streams; move single-stream filters to a separate select(...)"
                        .to_string(),
                );
            }
            return Err(
                "select(...) join key cannot reference multiple unjoined dimensions; join them in separate select(...) clauses first"
                    .to_string(),
            );
        };

        let mut left_keys = Vec::new();
        let mut right_keys = Vec::new();
        let mut next_pending = Vec::new();

        for clause in pending {
            let matched = if let Expr::Binary(bin) = strip_parens(&clause) {
                if matches!(bin.op, BinOp::Eq(_)) {
                    let l_refs = referenced_streams(&bin.left, active_streams);
                    let r_refs = referenced_streams(&bin.right, active_streams);
                    if l_refs.len() == 1 && r_refs.len() == 1 {
                        if l_refs[0] == left_id && r_refs[0] == right_id {
                            left_keys.push((*bin.left).clone());
                            right_keys.push((*bin.right).clone());
                            true
                        } else if l_refs[0] == right_id && r_refs[0] == left_id {
                            left_keys.push((*bin.right).clone());
                            right_keys.push((*bin.left).clone());
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                } else {
                    false
                }
            } else {
                false
            };
            if !matched {
                next_pending.push(clause);
            }
        }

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

        let left_idents: Vec<syn::Ident> =
            left_stream.pat.idents().into_iter().cloned().collect();
        let right_idents: Vec<syn::Ident> =
            right_stream.pat.idents().into_iter().cloned().collect();

        let left_all_default = left_idents.iter().all(|id| or_default.contains(id));
        let right_all_default = right_idents.iter().all(|id| or_default.contains(id));

        if !left_all_default {
            for id in &left_idents {
                if or_default.contains(id) && !used_defaults.contains(id) {
                    partial_hints.push((id.clone(), left_idents.clone()));
                }
            }
        }
        if !right_all_default {
            for id in &right_idents {
                if or_default.contains(id) && !used_defaults.contains(id) {
                    partial_hints.push((id.clone(), right_idents.clone()));
                }
            }
        }

        let kind = match (left_all_default, right_all_default) {
            (false, false) => JoinKind::Inner,
            (false, true) => JoinKind::Left,
            (true, false) => JoinKind::Right,
            (true, true) => JoinKind::Full,
        };

        // An inner join would silently drop rows from a stream that contains a
        // variable the user asked to default. This happens when an earlier join
        // in this same `select(...)` already defaulted that variable but its
        // stream has since absorbed a non-defaulted variable. The equivalent
        // split-`select(...)` form rejects this, so reject it here too rather
        // than letting the later join quietly ignore `#[or_default(...)]`.
        if kind == JoinKind::Inner {
            let hit = left_idents
                .iter()
                .find(|id| or_default.contains(*id))
                .map(|id| (id, &left_idents))
                .or_else(|| {
                    right_idents
                        .iter()
                        .find(|id| or_default.contains(*id))
                        .map(|id| (id, &right_idents))
                });
            if let Some((id, vars)) = hit {
                let names = vars
                    .iter()
                    .map(syn::Ident::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(format!(
                    "#[or_default(...)] variable `{id}` is part of an already-joined stream ({names}) that is not defaulted in this join; list all variables in that stream to default it, or split the joins into separate select(...) statements"
                ));
            }
        }

        if left_all_default {
            for id in left_idents {
                if !used_defaults.contains(&id) {
                    used_defaults.push(id);
                }
            }
        }
        if right_all_default {
            for id in right_idents {
                if !used_defaults.contains(&id) {
                    used_defaults.push(id);
                }
            }
        }

        let out_id = StreamId(*next_stream_id);
        *next_stream_id += 1;

        ops.push(StreamOp::Join {
            kind,
            out_id,
            left: left_stream.id,
            left_pat: left_stream.pat.clone(),
            left_keys,
            right: right_stream.id,
            right_pat: right_stream.pat.clone(),
            right_keys,
        });
        active_streams.push(ActiveStream {
            id: out_id,
            pat: BindPat::Pair(Box::new(left_stream.pat), Box::new(right_stream.pat)),
        });

        pending = next_pending;
    }

    for id in or_default {
        if !used_defaults.contains(id) {
            if let Some((_, vars)) = partial_hints.iter().find(|(hint_id, _)| hint_id == id) {
                let names = vars
                    .iter()
                    .map(syn::Ident::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(format!(
                    "#[or_default(...)] variable `{id}` is part of an already-joined stream ({names}); list all variables in that stream to allow defaulting it"
                ));
            }
            return Err(format!(
                "#[or_default(...)] variable `{id}` is not part of any join in this select(...)"
            ));
        }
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
        _ => {
            let body = stmts.iter().collect();
            let unit: Expr = syn::parse_quote! { () };
            Ok((body, unit))
        }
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

/// Parses a `#[group_by(<dim>)]` attribute into its single dimensional key identifier.
fn parse_group_by_attr(attr: &syn::Attribute) -> Result<syn::Ident, String> {
    if matches!(attr.meta, syn::Meta::Path(_)) {
        return Err(
            "#[group_by(...)] requires a dimensional variable, e.g. #[group_by(word)]; use #[reduce] for a global reduction"
                .to_string(),
        );
    }
    let args = attr
        .parse_args_with(
            syn::punctuated::Punctuated::<syn::Ident, syn::Token![,]>::parse_terminated,
        )
        .map_err(|_| {
            "#[group_by(...)] expects a single dimensional variable identifier, e.g. #[group_by(word)]"
                .to_string()
        })?;
    let mut iter = args.into_iter();
    let Some(first) = iter.next() else {
        return Err(
            "#[group_by(...)] requires a dimensional variable, e.g. #[group_by(word)]; use #[reduce] for a global reduction"
                .to_string(),
        );
    };
    if iter.next().is_some() {
        return Err(
            "#[group_by(...)] currently supports a single dimensional variable".to_string(),
        );
    }
    Ok(first)
}

fn parse_assign_add_target_from_block(block: &Block, target: &syn::Ident) -> Result<Expr, String> {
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

fn parse_reduce_assignments(
    block: &Block,
    targets: &[ReduceBinding],
) -> Result<Vec<ReduceAssign>, String> {
    if block.stmts.is_empty() {
        return Err("conditional reduction body must not be empty".to_string());
    }

    let mut assignments = Vec::with_capacity(block.stmts.len());
    for stmt in &block.stmts {
        let Stmt::Expr(Expr::Assign(assign), _) = stmt else {
            return Err(
                "conditional reduction body must consist of `<binding> = <expr>;` assignments"
                    .to_string(),
            );
        };
        let Expr::Path(lhs_path) = assign.left.as_ref() else {
            return Err("assignment target must be a #[reduce] binding identifier".to_string());
        };
        let Some(target) = lhs_path.path.get_ident() else {
            return Err(
                "assignment target must be a simple #[reduce] binding identifier".to_string(),
            );
        };
        if !targets.iter().any(|s| &s.name == target) {
            return Err(format!(
                "assignment target `{target}` is not a declared #[reduce] binding"
            ));
        }
        assignments.push(ReduceAssign {
            target: target.clone(),
            value: (*assign.right).clone(),
        });
    }

    Ok(assignments)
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
                    "mvar function must return a simple #[reduce] binding identifier".to_string(),
                );
            };
            Ok(segment.clone())
        }
        Expr::Call(call) if callee_is_ok(&call.func) && call.args.len() == 1 => {
            parse_return_ident(&call.args[0])
        }
        _ => Err("mvar function must return a simple #[reduce] binding identifier".to_string()),
    }
}

fn parse_return_idents(expr: &Expr) -> Result<Vec<syn::Ident>, String> {
    match expr {
        Expr::Path(path) => {
            let Some(segment) = path.path.get_ident() else {
                return Err("mvar function must return #[reduce] binding identifier(s)".to_string());
            };
            Ok(vec![segment.clone()])
        }
        Expr::Tuple(tuple) => tuple
            .elems
            .iter()
            .map(|elem| match elem {
                Expr::Path(p) => p.path.get_ident().cloned().ok_or_else(|| {
                    "tuple return elements must be simple #[reduce] binding identifiers".to_string()
                }),
                _ => Err(
                    "tuple return elements must be simple #[reduce] binding identifiers"
                        .to_string(),
                ),
            })
            .collect(),
        Expr::Call(call) if callee_is_ok(&call.func) && call.args.len() == 1 => {
            parse_return_idents(&call.args[0])
        }
        _ => Err("mvar function must return #[reduce] binding identifier(s)".to_string()),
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
                || call
                    .args
                    .iter()
                    .any(|arg| expr_references_ident(arg, ident))
        }
        Expr::MethodCall(call) => {
            expr_references_ident(&call.receiver, ident)
                || call
                    .args
                    .iter()
                    .any(|arg| expr_references_ident(arg, ident))
        }
        Expr::Field(field) => expr_references_ident(&field.base, ident),
        Expr::Index(index) => {
            expr_references_ident(&index.expr, ident) || expr_references_ident(&index.index, ident)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn analyze_err(item: ItemFn) -> String {
        match analyze(&item) {
            Ok(_) => panic!("expected analyze error"),
            Err(err) => err,
        }
    }

    #[test]
    fn rejects_bare_and_empty_or_default() {
        let bare = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<(u32, u32)>, ys: Vec<(u32, u32)>) {
                let a = from_seq(ctx, xs);
                let b = from_seq(ctx, ys);
                #[or_default]
                select(a.0 == b.0);
                let _ = (a, b);
            }
        });
        assert!(bare.contains("requires one or more variable names"), "{bare}");

        let empty = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<(u32, u32)>, ys: Vec<(u32, u32)>) {
                let a = from_seq(ctx, xs);
                let b = from_seq(ctx, ys);
                #[or_default()]
                select(a.0 == b.0);
                let _ = (a, b);
            }
        });
        assert!(empty.contains("requires at least one variable name"), "{empty}");
    }

    #[test]
    fn rejects_duplicate_attr_and_duplicate_ident() {
        let dup_attr = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<(u32, u32)>, ys: Vec<(u32, u32)>) {
                let a = from_seq(ctx, xs);
                let b = from_seq(ctx, ys);
                #[or_default(a)]
                #[or_default(b)]
                select(a.0 == b.0);
                let _ = (a, b);
            }
        });
        assert!(dup_attr.contains("duplicate #[or_default(...)]"), "{dup_attr}");

        let dup_ident = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<(u32, u32)>, ys: Vec<(u32, u32)>) {
                let a = from_seq(ctx, xs);
                let b = from_seq(ctx, ys);
                #[or_default(a, a)]
                select(a.0 == b.0);
                let _ = (a, b);
            }
        });
        assert!(dup_ident.contains("duplicate variable `a`"), "{dup_ident}");
    }

    #[test]
    fn rejects_unknown_and_unused_or_default_idents() {
        let unknown = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<(u32, u32)>, ys: Vec<(u32, u32)>) {
                let a = from_seq(ctx, xs);
                let b = from_seq(ctx, ys);
                #[or_default(missing)]
                select(a.0 == b.0);
                let _ = (a, b);
            }
        });
        assert!(unknown.contains("not an active dimensional binding"), "{unknown}");

        let unused = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<(u32, u32)>, ys: Vec<(u32, u32)>, zs: Vec<(u32, u32)>) {
                let a = from_seq(ctx, xs);
                let b = from_seq(ctx, ys);
                let c = from_seq(ctx, zs);
                #[or_default(c)]
                select(a.0 == b.0);
                let _ = (a, b, c);
            }
        });
        assert!(unused.contains("not part of any join"), "{unused}");
    }

    #[test]
    fn rejects_partial_joined_stream_defaulting() {
        let err = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<(u32, u32)>, ys: Vec<(u32, u32)>, zs: Vec<(u32, u32)>) {
                let a = from_seq(ctx, xs);
                let b = from_seq(ctx, ys);
                let c = from_seq(ctx, zs);
                select(a.0 == b.0);
                #[or_default(b)]
                select(b.1 == c.0);
                let _ = (a, b, c);
            }
        });
        assert!(err.contains("already-joined stream"), "{err}");
        assert!(err.contains("a, b"), "{err}");
    }

    #[test]
    fn rejects_defaulted_variable_in_later_inner_join() {
        let err = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<(u32, u32)>, ys: Vec<(u32, u32)>, zs: Vec<(u32, u32)>) {
                let a = from_seq(ctx, xs);
                let b = from_seq(ctx, ys);
                let c = from_seq(ctx, zs);
                #[or_default(a)]
                select(a.0 == b.0 && a.1 == c.0);
                let _ = (a, b, c);
            }
        });
        assert!(err.contains("already-joined stream"), "{err}");
        assert!(err.contains("a, b"), "{err}");
        assert!(err.contains("split the joins"), "{err}");
    }

    #[test]
    fn rejects_filters_in_or_default_select() {
        let single_gt = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<i32>) {
                let v = from_seq(ctx, xs);
                #[or_default(v)]
                select(v > 2);
                let _ = v;
            }
        });
        assert!(single_gt.contains("only supports equality join clauses"), "{single_gt}");

        let single_eq = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<i32>) {
                let v = from_seq(ctx, xs);
                #[or_default(v)]
                select(v == 2);
                let _ = v;
            }
        });
        assert!(single_eq.contains("only supports equality joins between distinct streams"), "{single_eq}");

        let mixed = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<(u32, u32)>, ys: Vec<(u32, u32)>) {
                let user = from_seq(ctx, xs);
                let order = from_seq(ctx, ys);
                #[or_default(order)]
                select(user.0 == order.0 && order.1 >= 150);
                let _ = (user, order);
            }
        });
        assert!(mixed.contains("only supports equality join clauses"), "{mixed}");
    }

    #[test]
    fn rejects_or_default_on_non_select_statements() {
        let on_let = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<i32>) {
                #[or_default(xs)]
                let v = from_seq(ctx, xs);
                let _ = v;
            }
        });
        assert!(on_let.contains("can only be applied to select(...)"), "{on_let}");

        let on_if = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<i32>) {
                let v = from_seq(ctx, xs);
                #[reduce]
                let mut total: i32;
                #[or_default(v)]
                if v > 0 {
                    total += v;
                }
                total
            }
        });
        assert!(on_if.contains("can only be applied to select(...)"), "{on_if}");

        let on_effect = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<i32>) {
                let v = from_seq(ctx, xs);
                #[or_default(v)]
                println!("{v}");
            }
        });
        assert!(on_effect.contains("can only be applied to select(...)"), "{on_effect}");
    }

    #[test]
    fn rejects_invalid_reduce_attrs() {
        let with_arg = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<i32>) -> i32 {
                let v = from_seq(ctx, xs);
                #[reduce(v)]
                let mut total: i32;
                total += v;
                total
            }
        });
        assert!(
            with_arg.contains("#[reduce] does not take arguments"),
            "{with_arg}"
        );

        let empty_parens = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<i32>) -> i32 {
                let v = from_seq(ctx, xs);
                #[reduce()]
                let mut total: i32;
                total += v;
                total
            }
        });
        assert!(
            empty_parens.contains("#[reduce] does not take arguments"),
            "{empty_parens}"
        );

        let dup = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<i32>) -> i32 {
                let v = from_seq(ctx, xs);
                #[reduce]
                #[reduce]
                let mut total: i32;
                total += v;
                total
            }
        });
        assert!(dup.contains("duplicate #[reduce]"), "{dup}");
    }

    #[test]
    fn rejects_invalid_group_by_attrs() {
        let bare = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<i32>) -> i32 {
                let v = from_seq(ctx, xs);
                #[group_by]
                let mut count: i32;
                count += 1;
                count
            }
        });
        assert!(bare.contains("requires a dimensional variable"), "{bare}");

        let empty = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<i32>) -> i32 {
                let v = from_seq(ctx, xs);
                #[group_by()]
                let mut count: i32;
                count += 1;
                count
            }
        });
        assert!(empty.contains("requires a dimensional variable"), "{empty}");

        let multi = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<(i32, i32)>, ys: Vec<(i32, i32)>) {
                let a = from_seq(ctx, xs);
                let b = from_seq(ctx, ys);
                select(a.0 == b.0);
                #[group_by(a, b)]
                let mut count: i32;
                count += 1;
                #[reduce]
                let mut total: i32;
                total += count;
                total
            }
        });
        assert!(
            multi.contains("single dimensional variable"),
            "{multi}"
        );

        let param_key = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, min: i64, max: i64) -> i64 {
                let v = range(ctx, min, max);
                #[group_by(min)]
                let mut total: i64;
                total += v;
                total
            }
        });
        assert!(
            param_key.contains("must be an active dimensional binding"),
            "{param_key}"
        );

        let dup = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<i32>) -> i32 {
                let v = from_seq(ctx, xs);
                #[group_by(v)]
                #[group_by(v)]
                let mut count: i32;
                count += 1;
                #[reduce]
                let mut total: i32;
                total += count;
                total
            }
        });
        assert!(dup.contains("duplicate #[group_by(...)]"), "{dup}");
    }

    #[test]
    fn rejects_combined_and_misplaced_reduction_attrs() {
        let combined = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<i32>) -> i32 {
                let v = from_seq(ctx, xs);
                #[reduce]
                #[group_by(v)]
                let mut count: i32;
                count += 1;
                count
            }
        });
        assert!(
            combined.contains("cannot combine #[reduce] and #[group_by(...)]"),
            "{combined}"
        );

        let on_if = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<i32>) -> i32 {
                let v = from_seq(ctx, xs);
                #[reduce]
                let mut total: i32;
                #[reduce]
                if v > 0 {
                    total += v;
                }
                total
            }
        });
        assert!(
            on_if.contains("can only be applied to let bindings"),
            "{on_if}"
        );

        let on_select = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<i32>) {
                let v = from_seq(ctx, xs);
                #[group_by(v)]
                select(v > 0);
                let _ = v;
            }
        });
        assert!(
            on_select.contains("can only be applied to let bindings"),
            "{on_select}"
        );

        let on_macro = analyze_err(syn::parse_quote! {
            fn f(ctx: &MvarCtx, xs: Vec<i32>) {
                let v = from_seq(ctx, xs);
                #[reduce]
                println!("{v}");
            }
        });
        assert!(
            on_macro.contains("can only be applied to let bindings"),
            "{on_macro}"
        );
    }
}

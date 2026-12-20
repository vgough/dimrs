use crate::analyze::{
    BindPat, JoinKind, KeyedReduction, MvarProgram, ProgramKind, StreamId, StreamOp,
};
use crate::naming::producer_path;
use crate::synthesize::SynthesisMode;
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{Expr, Signature};

pub fn synthesize(program: &MvarProgram, sig: &Signature, mode: SynthesisMode) -> TokenStream {
    let ctx_name = &program.ctx_name;
    let final_pat = &program.final_pat;
    let stream_ops_tokens = synthesize_stream_ops(program);
    let keyed = &program.keyed;

    let (build_body, extract_closure) = match &program.kind {
        ProgramKind::Sum {
            target,
            filter,
            sum_expr,
            return_ident: _,
        } => {
            let target_name = &target.name;
            let target_ty = binding_ty_tokens(&target.ty);
            let (keyed_tokens, elem_pat, filter_tokens) =
                synthesize_keyed_and_filter(keyed.as_ref(), final_pat, ctx_name, filter.as_ref());

            let sum_stage = quote! {
                #stream_ops_tokens
                #keyed_tokens
                #filter_tokens
                let __dim = ::mvar::__private::map(#ctx_name, __dim, |#elem_pat| {
                    let mut #target_name #target_ty = ::core::default::Default::default();
                    #target_name += #sum_expr;
                    #target_name
                })?;
                let __out = ::mvar::__private::sum_globally(#ctx_name, __dim)?;
            };

            if let Some(init_expr) = &target.init {
                (
                    quote! {
                        #sum_stage
                        let __init #target_ty = #init_expr;
                        ::core::result::Result::Ok((__out, __init))
                    },
                    quote! {
                        |__init, __collected| {
                            ::core::result::Result::Ok(::mvar::__private::add_assign_same(
                                __init,
                                ::mvar::__private::into_single(__collected)?,
                            ))
                        }
                    },
                )
            } else {
                (
                    quote! {
                        #sum_stage
                        ::core::result::Result::Ok((__out, ()))
                    },
                    quote! {
                        |(), __collected| ::mvar::__private::into_single(__collected)
                    },
                )
            }
        }
        ProgramKind::Collect {
            target,
            filter,
            push_expr,
            return_ident: _,
        } => {
            let target_ty = binding_ty_tokens(&target.ty);
            let target_init = default_or_init(&target.init);
            let (keyed_tokens, elem_pat, filter_tokens) =
                synthesize_keyed_and_filter(keyed.as_ref(), final_pat, ctx_name, filter.as_ref());

            (
                quote! {
                    #stream_ops_tokens
                    #keyed_tokens
                    #filter_tokens
                    let __dim = ::mvar::__private::map(#ctx_name, __dim, |#elem_pat| {
                        #push_expr
                    })?;
                    let __init #target_ty = #target_init;
                    ::core::result::Result::Ok((__dim, __init))
                },
                quote! {
                    |__init, __collected| {
                        ::core::result::Result::Ok(::mvar::__private::extend_collection(
                            __init,
                            __collected,
                        ))
                    }
                },
            )
        }
        ProgramKind::ConditionalReduce {
            targets,
            cond,
            assignments,
            return_idents: _,
        } => {
            let keyed_tokens = keyed
                .as_ref()
                .map(|s| synthesize_keyed(s, final_pat, ctx_name))
                .unwrap_or_default();

            let elem_pat = elem_pat_tokens(keyed.as_ref(), final_pat);
            let target_names: Vec<_> = targets.iter().map(|s| &s.name).collect();
            let target_inits: Vec<_> = targets
                .iter()
                .map(|s| {
                    let init_expr = default_or_init(&s.init);
                    if let Some(ty) = &s.ty {
                        quote! { { let __v: #ty = #init_expr; __v } }
                    } else {
                        init_expr
                    }
                })
                .collect();
            let assign_stmts: Vec<_> = assignments
                .iter()
                .map(|a| {
                    let target = &a.target;
                    let value = &a.value;
                    quote! { #target = #value; }
                })
                .collect();

            // For merging two partial accumulators `(s_0, s_1, ...)`, bind each
            // target's assigned source variable to the corresponding slot of
            // the incoming accumulator so the same condition & assignments can
            // compare and select between them.
            let merge_rhs_pats: Vec<_> = targets
                .iter()
                .enumerate()
                .map(|(idx, s)| {
                    assignments
                        .iter()
                        .find(|a| a.target == s.name)
                        .and_then(|a| match &a.value {
                            Expr::Path(p) => p.path.get_ident().cloned(),
                            _ => None,
                        })
                        .unwrap_or_else(|| format_ident!("__other_{idx}"))
                })
                .collect();

            let (acc_init, acc_mut_pat, acc_val, merge_rhs_pat) = if targets.len() == 1 {
                let only_init = &target_inits[0];
                let only_name = target_names[0];
                let only_rhs = &merge_rhs_pats[0];
                (
                    quote! { #only_init },
                    quote! { mut #only_name },
                    quote! { #only_name },
                    quote! { #only_rhs },
                )
            } else {
                (
                    quote! { ( #(#target_inits,)* ) },
                    quote! { ( #(mut #target_names,)* ) },
                    quote! { ( #(#target_names,)* ) },
                    quote! { ( #(#merge_rhs_pats,)* ) },
                )
            };

            (
                quote! {
                    #stream_ops_tokens
                    #keyed_tokens
                    let __out = ::mvar::__private::fold_globally(
                        #ctx_name,
                        __dim,
                        || #acc_init,
                        |#acc_mut_pat, #elem_pat| {
                            if #cond {
                                #(#assign_stmts)*
                            }
                            #acc_val
                        },
                        |#acc_mut_pat, #merge_rhs_pat| {
                            if #cond {
                                #(#assign_stmts)*
                            }
                            #acc_val
                        },
                    )?;
                    ::core::result::Result::Ok((__out, ()))
                },
                quote! {
                    |(), __collected| ::mvar::__private::into_single(__collected)
                },
            )
        }
        ProgramKind::Foreach {
            effects,
            return_expr,
        } => {
            let pat_tokens = final_pat.to_tokens();
            (
                quote! {
                    #stream_ops_tokens
                    let __out = ::mvar::__private::foreach(#ctx_name, __dim, |#pat_tokens| {
                        #(#effects;)*
                    })?;
                    ::core::result::Result::Ok((__out, ()))
                },
                quote! {
                    move |(), _| ::core::result::Result::Ok(#return_expr)
                },
            )
        }
    };

    wrap_pipeline(ctx_name, sig, mode, build_body, extract_closure)
}

fn wrap_pipeline(
    ctx_name: &syn::Ident,
    sig: &Signature,
    mode: SynthesisMode,
    build_body: TokenStream,
    extract_closure: TokenStream,
) -> TokenStream {
    match mode {
        SynthesisMode::LazyRecipe => quote! {
            ::mvar::__private::build_recipe(
                #ctx_name,
                NAME,
                || {
                    #build_body
                },
                #extract_closure,
            )
        },
        SynthesisMode::Eager => {
            let call = quote! {
                ::mvar::__private::run_eager(
                    #ctx_name,
                    NAME,
                    || {
                        #build_body
                    },
                    #extract_closure,
                )
            };
            if matches!(sig.output, syn::ReturnType::Default) {
                quote! {
                    {
                        let _ = #call;
                    }
                }
            } else {
                call
            }
        }
    }
}

fn elem_pat_tokens(keyed: Option<&KeyedReduction>, final_pat: &BindPat) -> TokenStream {
    if let Some(s) = keyed {
        let basis_name = &s.basis;
        let keyed_name = &s.name;
        quote! { (#basis_name, #keyed_name) }
    } else {
        final_pat.to_tokens()
    }
}

fn synthesize_keyed_and_filter(
    keyed: Option<&KeyedReduction>,
    final_pat: &BindPat,
    ctx_name: &syn::Ident,
    filter: Option<&Expr>,
) -> (TokenStream, TokenStream, TokenStream) {
    let keyed_tokens = keyed
        .map(|s| synthesize_keyed(s, final_pat, ctx_name))
        .unwrap_or_default();
    let elem_pat = elem_pat_tokens(keyed, final_pat);

    let filter_tokens = if let Some(predicate) = filter {
        quote! {
            let __dim = ::mvar::__private::filter(#ctx_name, __dim, |#elem_pat| #predicate)?;
        }
    } else {
        TokenStream::new()
    };

    (keyed_tokens, elem_pat, filter_tokens)
}

fn binding_ty_tokens(ty: &Option<syn::Type>) -> TokenStream {
    match ty {
        Some(ty) => quote! { : #ty },
        None => TokenStream::new(),
    }
}

fn default_or_init(init: &Option<Expr>) -> TokenStream {
    match init {
        Some(expr) => quote! { #expr },
        None => quote! { ::core::default::Default::default() },
    }
}

fn synthesize_keyed(
    keyed: &KeyedReduction,
    final_pat: &BindPat,
    ctx_name: &syn::Ident,
) -> TokenStream {
    let pat_tokens = final_pat.to_tokens();
    let basis_name = &keyed.basis;
    let keyed_name = &keyed.name;
    let keyed_ty = binding_ty_tokens(&keyed.ty);
    let add_expr = &keyed.add_expr;

    let filter_tokens = if let Some(pred) = &keyed.filter {
        quote! {
            let __dim = ::mvar::__private::filter(#ctx_name, __dim, |#pat_tokens| #pred)?;
        }
    } else {
        TokenStream::new()
    };

    let to_kv = quote! {
        |#pat_tokens| {
            let mut #keyed_name #keyed_ty = ::core::default::Default::default();
            #keyed_name += #add_expr;
            (#basis_name, #keyed_name)
        }
    };

    let sum_tokens = if let Some(init_expr) = &keyed.init {
        quote! {
            let __dim = ::mvar::__private::sum_per_key_with_init(
                #ctx_name,
                __dim,
                #to_kv,
                || {
                    let #keyed_name #keyed_ty = #init_expr;
                    #keyed_name
                },
            )?;
        }
    } else {
        quote! {
            let __dim = ::mvar::__private::sum_per_key(#ctx_name, __dim, #to_kv)?;
        }
    };

    quote! {
        #filter_tokens
        #sum_tokens
    }
}

fn stream_ident(id: StreamId) -> syn::Ident {
    format_ident!("__stream_{}", id.0)
}

fn synthesize_stream_ops(program: &MvarProgram) -> TokenStream {
    let ctx_name = &program.ctx_name;

    let op_tokens = program.ops.iter().map(|op| match op {
        StreamOp::Source { id, dim } => {
            let s_ident = stream_ident(*id);
            let producer_callee = producer_path(&dim.callee);
            let producer_args = &dim.args;
            quote! {
                let #s_ident = #producer_callee(#producer_args);
            }
        }
        StreamOp::FlatMap {
            stream,
            input_pat,
            callee,
            non_ctx_args,
            ..
        } => {
            let s_ident = stream_ident(*stream);
            let pat_tokens = input_pat.to_tokens();
            let step_producer = producer_path(callee);
            quote! {
                let #s_ident = ::mvar::__private::flat_map_gen(
                    #ctx_name,
                    #s_ident,
                    |__sub_ctx, #pat_tokens| #step_producer(__sub_ctx, #(#non_ctx_args),*),
                )?;
            }
        }
        StreamOp::Map {
            stream,
            input_pat,
            expr,
            ..
        } => {
            let s_ident = stream_ident(*stream);
            let pat_tokens = input_pat.to_tokens();
            quote! {
                let #s_ident = ::mvar::__private::map(#ctx_name, #s_ident, |#pat_tokens| #expr)?;
            }
        }
        StreamOp::Filter {
            stream,
            input_pat,
            predicate,
        } => {
            let s_ident = stream_ident(*stream);
            let pat_tokens = input_pat.to_tokens();
            quote! {
                let #s_ident = ::mvar::__private::filter(#ctx_name, #s_ident, |#pat_tokens| #predicate)?;
            }
        }
        StreamOp::Inspect {
            stream,
            input_pat,
            effect,
        } => {
            let s_ident = stream_ident(*stream);
            let pat_tokens = input_pat.to_tokens();
            quote! {
                let #s_ident = ::mvar::__private::inspect(#ctx_name, #s_ident, |#pat_tokens| {
                    #effect;
                    #pat_tokens
                })?;
            }
        }
        StreamOp::Join {
            kind,
            out_id,
            left,
            left_pat,
            left_keys,
            right,
            right_pat,
            right_keys,
        } => {
            let out_ident = stream_ident(*out_id);
            let left_ident = stream_ident(*left);
            let right_ident = stream_ident(*right);
            let l_pat = left_pat.to_tokens();
            let r_pat = right_pat.to_tokens();
            let l_key = synthesize_key_expr(left_keys);
            let r_key = synthesize_key_expr(right_keys);
            let join_fn = match kind {
                JoinKind::Inner => format_ident!("join_inner"),
                JoinKind::Left => format_ident!("join_left"),
                JoinKind::Right => format_ident!("join_right"),
                JoinKind::Full => format_ident!("join_full"),
            };
            quote! {
                let #out_ident = ::mvar::__private::#join_fn(
                    #ctx_name,
                    #left_ident,
                    |#l_pat| {
                        let __key = #l_key;
                        (__key, #l_pat)
                    },
                    #right_ident,
                    |#r_pat| {
                        let __key = #r_key;
                        (__key, #r_pat)
                    },
                )?;
            }
        }
    });

    let final_ident = stream_ident(program.final_stream);
    quote! {
        #(#op_tokens)*
        let __dim = #final_ident;
    }
}

fn synthesize_key_expr(keys: &[Expr]) -> TokenStream {
    match keys {
        [single] => quote! { ::core::clone::Clone::clone(&(#single)) },
        many => quote! { ( #( ::core::clone::Clone::clone(&(#many)) ),* ) },
    }
}

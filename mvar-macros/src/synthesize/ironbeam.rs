use crate::analyze::{BindPat, KeyedReduction, MvarProgram, ProgramKind, StreamId, StreamOp};
use crate::naming::producer_path;
use crate::synthesize::SynthesisMode;
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{Expr, Signature};

pub fn synthesize(program: &MvarProgram, sig: &Signature, mode: SynthesisMode) -> TokenStream {
    let ctx_name = &program.ctx_name;
    let final_pat = &program.final_pat;
    let lazy = mode == SynthesisMode::LazyRecipe;
    let unwrap_step = if lazy {
        quote! { ? }
    } else {
        quote! { .expect("mvar pipeline build failed") }
    };
    let stream_ops_tokens = synthesize_stream_ops(program, &unwrap_step);
    let keyed = &program.keyed;

    match &program.kind {
        ProgramKind::Sum {
            target,
            filter,
            sum_expr,
            return_ident,
        } => {
            let target_name = &target.name;
            let target_ty = binding_ty_tokens(&target.ty);
            let (keyed_tokens, _elem_bind_ref, elem_bind_val, filter_tokens) =
                synthesize_keyed_and_filter(
                    keyed.as_ref(),
                    final_pat,
                    ctx_name,
                    &unwrap_step,
                    filter.as_ref(),
                );

            let map_sum_tokens = quote! {
                let __dim = __dim.map_named(&#ctx_name.next_key("map"), |__val| {
                    #elem_bind_val
                    let mut #target_name #target_ty = ::core::default::Default::default();
                    #target_name += #sum_expr;
                    #target_name
                })#unwrap_step;
            };

            if lazy {
                let terminal_ident = format_ident!("__out");
                let (init_tokens, extract_tokens) = if let Some(init_expr) = &target.init {
                    (
                        quote! {
                            let mut #target_name #target_ty = #init_expr;
                        },
                        quote! {
                            let __vec = __collected?;
                            let __sum = __vec.into_iter().next().ok_or_else(|| {
                                ::anyhow::anyhow!("mvar pipeline produced no elements")
                            })?;
                            let __apply_sum = |__acc: &mut _, __delta| {
                                let _ = [&*__acc, &__delta];
                                *__acc += __delta;
                            };
                            __apply_sum(&mut #target_name, __sum);
                            ::core::result::Result::Ok(#return_ident)
                        },
                    )
                } else {
                    (
                        TokenStream::new(),
                        quote! {
                            let __vec = __collected?;
                            let #target_name #target_ty = __vec.into_iter().next().ok_or_else(|| {
                                ::anyhow::anyhow!("mvar pipeline produced no elements")
                            })?;
                            ::core::result::Result::Ok(#return_ident)
                        },
                    )
                };
                let build_tokens = quote! {
                    #stream_ops_tokens
                    #keyed_tokens
                    #filter_tokens
                    #map_sum_tokens
                    #init_tokens
                    let #terminal_ident = ::mvar::__private::ElementwiseExt::sum_globally_named(
                        &__dim,
                        &#ctx_name.next_key("sum_globally"),
                    )?;
                };
                wrap_lazy_recipe(ctx_name, build_tokens, &terminal_ident, extract_tokens)
            } else {
                let return_tokens = if matches!(sig.output, syn::ReturnType::Default) {
                    quote! {}
                } else {
                    quote! { #return_ident }
                };

                let finish_tokens = if let Some(init_expr) = &target.init {
                    quote! {
                        let mut #target_name #target_ty = #init_expr;
                        let __sum = __vec
                            .into_iter()
                            .next()
                            .expect("mvar pipeline produced no elements");
                        let __apply_sum = |__acc: &mut _, __delta| {
                            let _ = [&*__acc, &__delta];
                            *__acc += __delta;
                        };
                        __apply_sum(&mut #target_name, __sum);
                    }
                } else {
                    quote! {
                        let #target_name #target_ty = __vec
                            .into_iter()
                            .next()
                            .expect("mvar pipeline produced no elements");
                    }
                };

                quote! {
                    {
                        #stream_ops_tokens
                        #keyed_tokens
                        #filter_tokens
                        #map_sum_tokens
                        let __out = ::mvar::__private::ElementwiseExt::sum_globally_named(
                            &__dim,
                            &#ctx_name.next_key("sum_globally"),
                        )
                        .expect("mvar pipeline build failed");
                        let __vec = #ctx_name.collect(__out).expect("mvar pipeline failed");
                        #finish_tokens
                        #return_tokens
                    }
                }
            }
        }
        ProgramKind::Collect {
            target,
            filter,
            push_expr,
            return_ident,
        } => {
            let target_name = &target.name;
            let target_ty = binding_ty_tokens(&target.ty);
            let target_init = default_or_init(&target.init);
            let (keyed_tokens, _elem_bind_ref, elem_bind_val, filter_tokens) =
                synthesize_keyed_and_filter(
                    keyed.as_ref(),
                    final_pat,
                    ctx_name,
                    &unwrap_step,
                    filter.as_ref(),
                );

            let map_push_tokens = quote! {
                let __dim = __dim.map_named(&#ctx_name.next_key("map"), |__val| {
                    #elem_bind_val
                    #push_expr
                })#unwrap_step;
            };

            if lazy {
                let terminal_ident = format_ident!("__dim");
                let build_tokens = quote! {
                    #stream_ops_tokens
                    #keyed_tokens
                    #filter_tokens
                    #map_push_tokens
                    let mut #target_name #target_ty = #target_init;
                };
                let extract_tokens = quote! {
                    #target_name.extend(__collected?);
                    ::core::result::Result::Ok(#return_ident)
                };
                wrap_lazy_recipe(ctx_name, build_tokens, &terminal_ident, extract_tokens)
            } else {
                let return_tokens = if matches!(sig.output, syn::ReturnType::Default) {
                    quote! {}
                } else {
                    quote! { #return_ident }
                };

                quote! {
                    {
                        #stream_ops_tokens
                        #keyed_tokens
                        #filter_tokens
                        #map_push_tokens
                        let mut #target_name #target_ty = #target_init;
                        #target_name.extend(
                            #ctx_name.collect(__dim).expect("mvar pipeline failed"),
                        );
                        #return_tokens
                    }
                }
            }
        }
        ProgramKind::ConditionalReduce {
            targets,
            cond,
            assignments,
            return_idents,
        } => {
            let keyed_tokens = keyed
                .as_ref()
                .map(|s| synthesize_keyed(s, final_pat, ctx_name, &unwrap_step))
                .unwrap_or_default();

            let elem_pat = if let Some(s) = keyed {
                let basis_name = &s.basis;
                let keyed_name = &s.name;
                quote! { (#basis_name, #keyed_name) }
            } else {
                final_pat.to_tokens()
            };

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

            let return_expr_tokens = if return_idents.len() == 1 {
                let r = &return_idents[0];
                quote! { #r }
            } else {
                quote! { ( #(#return_idents),* ) }
            };

            let (acc_init, acc_mut_pat, acc_val, merge_rhs_pat, extract_pat) =
                if targets.len() == 1 {
                    let only_init = &target_inits[0];
                    let only_name = target_names[0];
                    let only_rhs = &merge_rhs_pats[0];
                    (
                        quote! { #only_init },
                        quote! { mut #only_name },
                        quote! { #only_name },
                        quote! { #only_rhs },
                        quote! { #only_name },
                    )
                } else {
                    (
                        quote! { ( #(#target_inits,)* ) },
                        quote! { ( #(mut #target_names,)* ) },
                        quote! { ( #(#target_names,)* ) },
                        quote! { ( #(#merge_rhs_pats,)* ) },
                        quote! { ( #(#target_names,)* ) },
                    )
                };

            let fold_tokens = quote! {
                let __out = __dim.combine_globally_lifted_named(
                    &#ctx_name.next_key("combine_globally"),
                    ::mvar::Fold {
                        init: || #acc_init,
                        step: |#acc_mut_pat, #elem_pat| {
                            if #cond {
                                #(#assign_stmts)*
                            }
                            #acc_val
                        },
                        merge: |#acc_mut_pat, #merge_rhs_pat| {
                            if #cond {
                                #(#assign_stmts)*
                            }
                            #acc_val
                        },
                    },
                )#unwrap_step;
            };

            if lazy {
                let terminal_ident = format_ident!("__out");
                let build_tokens = quote! {
                    #stream_ops_tokens
                    #keyed_tokens
                    #fold_tokens
                };
                let extract_tokens = quote! {
                    let __vec = __collected?;
                    let #extract_pat = __vec.into_iter().next().ok_or_else(|| {
                        ::anyhow::anyhow!("mvar pipeline produced no elements")
                    })?;
                    ::core::result::Result::Ok(#return_expr_tokens)
                };
                wrap_lazy_recipe(ctx_name, build_tokens, &terminal_ident, extract_tokens)
            } else {
                let return_tokens = if matches!(sig.output, syn::ReturnType::Default) {
                    quote! {}
                } else {
                    return_expr_tokens
                };

                quote! {
                    {
                        #stream_ops_tokens
                        #keyed_tokens
                        #fold_tokens
                        let __vec = #ctx_name.collect(__out).expect("mvar pipeline failed");
                        let #extract_pat = __vec
                            .into_iter()
                            .next()
                            .expect("mvar pipeline produced no elements");
                        #return_tokens
                    }
                }
            }
        }
        ProgramKind::Foreach {
            effects,
            return_expr,
        } => {
            let pat_tokens = final_pat.to_tokens();
            if lazy {
                let terminal_ident = format_ident!("__out");
                let build_tokens = quote! {
                    #stream_ops_tokens
                    let #terminal_ident = __dim.map_named(&#ctx_name.next_key("map"), |__val| {
                        let #pat_tokens = __val;
                        #(#effects;)*
                        0u8
                    })?;
                };
                let extract_tokens = quote! {
                    let _ = __collected?;
                    ::core::result::Result::Ok(#return_expr)
                };
                wrap_lazy_recipe(ctx_name, build_tokens, &terminal_ident, extract_tokens)
            } else {
                let return_tokens = if matches!(sig.output, syn::ReturnType::Default) {
                    quote! {}
                } else {
                    quote! { #return_expr }
                };

                quote! {
                    {
                        #stream_ops_tokens
                        let __out = __dim.map_named(&#ctx_name.next_key("map"), |__val| {
                            let #pat_tokens = __val;
                            #(#effects;)*
                            0u8
                        })
                        .expect("mvar pipeline build failed");
                        let _ = #ctx_name.collect(__out).expect("mvar pipeline failed");
                        #return_tokens
                    }
                }
            }
        }
    }
}

fn wrap_lazy_recipe(
    ctx_name: &syn::Ident,
    build_tokens: TokenStream,
    terminal_ident: &syn::Ident,
    extract_tokens: TokenStream,
) -> TokenStream {
    quote! {
        match (|| -> ::anyhow::Result<_> {
            #build_tokens
            let __terminal = #terminal_ident.output(&#ctx_name.next_key("output"))?;
            ::core::result::Result::Ok(::mvar::Recipe::from_output(
                #ctx_name.pipeline(),
                __terminal,
                #ctx_name.execution_mode(),
                move |__collected| {
                    #extract_tokens
                },
            ))
        })() {
            ::core::result::Result::Ok(__p) => __p,
            ::core::result::Result::Err(__err) => {
                let __msg = __err.to_string();
                ::mvar::Recipe::from_build_error(::core::convert::Into::into(__err), __msg)
            }
        }
    }
}

fn synthesize_keyed_and_filter(
    keyed: Option<&KeyedReduction>,
    final_pat: &BindPat,
    ctx_name: &syn::Ident,
    unwrap_step: &TokenStream,
    filter: Option<&Expr>,
) -> (TokenStream, TokenStream, TokenStream, TokenStream) {
    let keyed_tokens = keyed
        .map(|s| synthesize_keyed(s, final_pat, ctx_name, unwrap_step))
        .unwrap_or_default();

    let (elem_bind_ref, elem_bind_val) = if let Some(s) = keyed {
        let basis_name = &s.basis;
        let keyed_name = &s.name;
        (
            quote! {
                let (#basis_name, #keyed_name) = ::core::clone::Clone::clone(__val);
            },
            quote! {
                let (#basis_name, #keyed_name) = __val;
            },
        )
    } else {
        let pat_tokens = final_pat.to_tokens();
        (
            quote! {
                let #pat_tokens = ::core::clone::Clone::clone(__val);
            },
            quote! {
                let #pat_tokens = __val;
            },
        )
    };

    let filter_tokens = if let Some(predicate) = filter {
        quote! {
            let __dim = __dim.filter_named(&#ctx_name.next_key("filter"), |__val| {
                #elem_bind_ref
                #predicate
            })#unwrap_step;
        }
    } else {
        TokenStream::new()
    };

    (keyed_tokens, elem_bind_ref, elem_bind_val, filter_tokens)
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
    unwrap_step: &TokenStream,
) -> TokenStream {
    let pat_tokens = final_pat.to_tokens();
    let basis_name = &keyed.basis;
    let keyed_name = &keyed.name;
    let keyed_ty = binding_ty_tokens(&keyed.ty);
    let add_expr = &keyed.add_expr;

    let filter_tokens = if let Some(pred) = &keyed.filter {
        quote! {
            let __dim = __dim.filter_named(&#ctx_name.next_key("filter"), |__val| {
                let #pat_tokens = ::core::clone::Clone::clone(__val);
                #pred
            })#unwrap_step;
        }
    } else {
        TokenStream::new()
    };

    let init_override_tokens = if let Some(init_expr) = &keyed.init {
        quote! {
            let __dim = __dim
                .map_named(&#ctx_name.next_key("map"), |(__k, __sum)| {
                    let mut #keyed_name #keyed_ty = #init_expr;
                    let __apply_sum = |__acc: &mut _, __delta| {
                        let _ = [&*__acc, &__delta];
                        *__acc += __delta;
                    };
                    __apply_sum(&mut #keyed_name, __sum);
                    (__k, #keyed_name)
                })#unwrap_step;
        }
    } else {
        TokenStream::new()
    };

    quote! {
        #filter_tokens
        let __dim = __dim
            .map_named(&#ctx_name.next_key("map"), |__val| {
                let #pat_tokens = __val;
                let mut #keyed_name #keyed_ty = ::core::default::Default::default();
                #keyed_name += #add_expr;
                (#basis_name, #keyed_name)
            })#unwrap_step;
        let __dim = ::mvar::__private::KeyedExt::sum_per_key_named(
            &__dim,
            &#ctx_name.next_key("sum_per_key"),
        )#unwrap_step;
        #init_override_tokens
    }
}

fn stream_ident(id: StreamId) -> syn::Ident {
    format_ident!("__stream_{}", id.0)
}

fn synthesize_stream_ops(program: &MvarProgram, unwrap_step: &TokenStream) -> TokenStream {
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
                let #s_ident = #s_ident.flat_map_named(&#ctx_name.next_key("flat_map"), |__val| {
                    let #pat_tokens = __val;
                    let __sub_ctx = ::mvar::MvarCtx::new();
                    let __sub_coll = #step_producer(&__sub_ctx, #(#non_ctx_args),*);
                    ::mvar::MvarCtx::collect(&__sub_ctx, __sub_coll)
                        .expect("mvar generator failed")
                })#unwrap_step;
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
                let #s_ident = #s_ident.map_named(&#ctx_name.next_key("map"), |__val| {
                    let #pat_tokens = __val;
                    #expr
                })#unwrap_step;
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
                let #s_ident = #s_ident.filter_named(&#ctx_name.next_key("filter"), |__val| {
                    let #pat_tokens = ::core::clone::Clone::clone(__val);
                    #predicate
                })#unwrap_step;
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
                let #s_ident = #s_ident.map_named(&#ctx_name.next_key("inspect"), |__val| {
                    let #pat_tokens = __val;
                    #effect;
                    #pat_tokens
                })#unwrap_step;
            }
        }
        StreamOp::JoinInner {
            out_id,
            left,
            left_pat,
            left_key,
            right,
            right_pat,
            right_key,
        } => {
            let out_ident = stream_ident(*out_id);
            let left_ident = stream_ident(*left);
            let right_ident = stream_ident(*right);
            let l_pat = left_pat.to_tokens();
            let r_pat = right_pat.to_tokens();
            quote! {
                let __join_left = #left_ident.map_named(&#ctx_name.next_key("key_by"), |__val| {
                    let #l_pat = __val;
                    let __key = ::core::clone::Clone::clone(&(#left_key));
                    (__key, #l_pat)
                })#unwrap_step;
                let __join_right = #right_ident.map_named(&#ctx_name.next_key("key_by"), |__val| {
                    let #r_pat = __val;
                    let __key = ::core::clone::Clone::clone(&(#right_key));
                    (__key, #r_pat)
                })#unwrap_step;
                let #out_ident = __join_left
                    .join_inner_named(&#ctx_name.next_key("join_inner"), &__join_right)#unwrap_step
                    .map_named(&#ctx_name.next_key("join_flatten"), |(_, (__l, __r))| (__l, __r))#unwrap_step;
            }
        }
    });

    let final_ident = stream_ident(program.final_stream);
    quote! {
        #(#op_tokens)*
        let __dim = #final_ident;
    }
}

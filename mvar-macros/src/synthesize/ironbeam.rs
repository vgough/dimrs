use crate::analyze::{BindPat, MvarProgram, ProgramKind, ScopedReduction, StreamId, StreamOp};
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
    let scoped = &program.scoped;

    match &program.kind {
        ProgramKind::Sum {
            singleton,
            filter,
            sum_expr,
            return_ident,
        } => {
            let singleton_name = &singleton.name;
            let singleton_init = &singleton.init;
            let (scoped_tokens, _elem_bind_ref, elem_bind_val, filter_tokens) =
                synthesize_scoped_and_filter(
                    scoped.as_ref(),
                    final_pat,
                    ctx_name,
                    &unwrap_step,
                    filter.as_ref(),
                );

            let map_sum_tokens = quote! {
                let __dim = __dim.map_named(&#ctx_name.next_key("map"), |__val| {
                    #elem_bind_val
                    let mut #singleton_name = #singleton_init;
                    #singleton_name += #sum_expr;
                    #singleton_name
                })#unwrap_step;
            };

            if lazy {
                let terminal_ident = format_ident!("__out");
                let build_tokens = quote! {
                    #stream_ops_tokens
                    #scoped_tokens
                    #filter_tokens
                    #map_sum_tokens
                    let #terminal_ident = ::mvar::__private::ElementwiseExt::sum_globally_named(
                        &__dim,
                        &#ctx_name.next_key("sum_globally"),
                    )?;
                };
                let extract_tokens = quote! {
                    let __vec = __collected?;
                    let #singleton_name = __vec.into_iter().next().ok_or_else(|| {
                        ::anyhow::anyhow!("mvar pipeline produced no elements")
                    })?;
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
                        #scoped_tokens
                        #filter_tokens
                        #map_sum_tokens
                        let __out = ::mvar::__private::ElementwiseExt::sum_globally_named(
                            &__dim,
                            &#ctx_name.next_key("sum_globally"),
                        )
                        .expect("mvar pipeline build failed");
                        let __vec = #ctx_name.collect(__out).expect("mvar pipeline failed");
                        let #singleton_name = __vec
                            .into_iter()
                            .next()
                            .expect("mvar pipeline produced no elements");
                        #return_tokens
                    }
                }
            }
        }
        ProgramKind::Collect {
            singleton,
            filter,
            push_expr,
            return_ident,
        } => {
            let singleton_name = &singleton.name;
            let singleton_init = &singleton.init;
            let (scoped_tokens, _elem_bind_ref, elem_bind_val, filter_tokens) =
                synthesize_scoped_and_filter(
                    scoped.as_ref(),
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
                    #scoped_tokens
                    #filter_tokens
                    #map_push_tokens
                    let mut #singleton_name = #singleton_init;
                };
                let extract_tokens = quote! {
                    #singleton_name.extend(__collected?);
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
                        #scoped_tokens
                        #filter_tokens
                        #map_push_tokens
                        let mut #singleton_name = #singleton_init;
                        #singleton_name.extend(
                            #ctx_name.collect(__dim).expect("mvar pipeline failed"),
                        );
                        #return_tokens
                    }
                }
            }
        }
        ProgramKind::ConditionalReduce {
            singletons,
            cond,
            assignments,
            return_idents,
        } => {
            let scoped_tokens = scoped
                .as_ref()
                .map(|s| synthesize_scoped(s, final_pat, ctx_name, &unwrap_step))
                .unwrap_or_default();

            let elem_pat = if let Some(s) = scoped {
                let basis_name = &s.basis;
                let scoped_name = &s.name;
                quote! { (#basis_name, #scoped_name) }
            } else {
                final_pat.to_tokens()
            };

            let singleton_names: Vec<_> = singletons.iter().map(|s| &s.name).collect();
            let singleton_inits: Vec<_> = singletons.iter().map(|s| &s.init).collect();
            let assign_stmts: Vec<_> = assignments
                .iter()
                .map(|a| {
                    let target = &a.target;
                    let value = &a.value;
                    quote! { #target = #value; }
                })
                .collect();

            // For merging two partial accumulators `(s_0, s_1, ...)`, bind each
            // singleton's assigned source variable to the corresponding slot of
            // the incoming accumulator so the same condition & assignments can
            // compare and select between them.
            let merge_rhs_pats: Vec<_> = singletons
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

            let fold_tokens = quote! {
                let __out = __dim.combine_globally_lifted_named(
                    &#ctx_name.next_key("combine_globally"),
                    ::mvar::Fold {
                        init: || ( #(#singleton_inits,)* ),
                        step: |( #(mut #singleton_names,)* ), #elem_pat| {
                            if #cond {
                                #(#assign_stmts)*
                            }
                            ( #(#singleton_names,)* )
                        },
                        merge: |( #(mut #singleton_names,)* ), ( #(#merge_rhs_pats,)* )| {
                            if #cond {
                                #(#assign_stmts)*
                            }
                            ( #(#singleton_names,)* )
                        },
                    },
                )#unwrap_step;
            };

            if lazy {
                let terminal_ident = format_ident!("__out");
                let build_tokens = quote! {
                    #stream_ops_tokens
                    #scoped_tokens
                    #fold_tokens
                };
                let extract_tokens = quote! {
                    let __vec = __collected?;
                    let ( #(#singleton_names,)* ) = __vec.into_iter().next().ok_or_else(|| {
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
                        #scoped_tokens
                        #fold_tokens
                        let __vec = #ctx_name.collect(__out).expect("mvar pipeline failed");
                        let ( #(#singleton_names,)* ) = __vec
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

fn synthesize_scoped_and_filter(
    scoped: Option<&ScopedReduction>,
    final_pat: &BindPat,
    ctx_name: &syn::Ident,
    unwrap_step: &TokenStream,
    filter: Option<&Expr>,
) -> (TokenStream, TokenStream, TokenStream, TokenStream) {
    let scoped_tokens = scoped
        .map(|s| synthesize_scoped(s, final_pat, ctx_name, unwrap_step))
        .unwrap_or_default();

    let (elem_bind_ref, elem_bind_val) = if let Some(s) = scoped {
        let basis_name = &s.basis;
        let scoped_name = &s.name;
        (
            quote! {
                let (#basis_name, #scoped_name) = ::core::clone::Clone::clone(__val);
            },
            quote! {
                let (#basis_name, #scoped_name) = __val;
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

    (scoped_tokens, elem_bind_ref, elem_bind_val, filter_tokens)
}

fn synthesize_scoped(
    scoped: &ScopedReduction,
    final_pat: &BindPat,
    ctx_name: &syn::Ident,
    unwrap_step: &TokenStream,
) -> TokenStream {
    let pat_tokens = final_pat.to_tokens();
    let basis_name = &scoped.basis;
    let scoped_name = &scoped.name;
    let scoped_init = &scoped.init;
    let add_expr = &scoped.add_expr;

    let filter_tokens = if let Some(pred) = &scoped.filter {
        quote! {
            let __dim = __dim.filter_named(&#ctx_name.next_key("filter"), |__val| {
                let #pat_tokens = ::core::clone::Clone::clone(__val);
                #pred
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
                let mut #scoped_name = #scoped_init;
                #scoped_name += #add_expr;
                (#basis_name, #scoped_name)
            })#unwrap_step;
        let __dim = ::mvar::__private::KeyedExt::sum_per_key_named(
            &__dim,
            &#ctx_name.next_key("sum_per_key"),
        )#unwrap_step;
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

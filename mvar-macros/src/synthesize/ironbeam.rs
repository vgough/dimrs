use crate::analyze::{DimStep, MvarProgram, ProgramKind, ScopedReduction};
use crate::naming::producer_path;
use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{Expr, Signature};

pub fn synthesize(program: &MvarProgram, sig: &Signature, fallible: bool) -> TokenStream {
    let ctx_name = &program.ctx_name;
    let dim_name = program.active_dim_name();
    let unwrap_step = if fallible {
        quote! { ? }
    } else {
        quote! { .expect("mvar pipeline build failed") }
    };
    let dim_chain_tokens = synthesize_dim_chain(program, &unwrap_step);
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
                    dim_name,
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

            if fallible {
                quote! {
                    {
                        #dim_chain_tokens
                        #scoped_tokens
                        #filter_tokens
                        #map_sum_tokens
                        let __out = ::mvar::__private::ElementwiseExt::sum_globally_named(
                            &__dim,
                            &#ctx_name.next_key("sum_globally"),
                        )?;
                        let __vec = #ctx_name.collect(__out)?;
                        let #singleton_name = __vec.into_iter().next().ok_or_else(|| {
                            ::anyhow::anyhow!("mvar pipeline produced no elements")
                        })?;
                        ::core::result::Result::Ok(#return_ident)
                    }
                }
            } else {
                let return_tokens = if matches!(sig.output, syn::ReturnType::Default) {
                    quote! {}
                } else {
                    quote! { #return_ident }
                };

                quote! {
                    {
                        #dim_chain_tokens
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
                    dim_name,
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

            if fallible {
                quote! {
                    {
                        #dim_chain_tokens
                        #scoped_tokens
                        #filter_tokens
                        #map_push_tokens
                        let mut #singleton_name = #singleton_init;
                        #singleton_name.extend(#ctx_name.collect(__dim)?);
                        ::core::result::Result::Ok(#return_ident)
                    }
                }
            } else {
                let return_tokens = if matches!(sig.output, syn::ReturnType::Default) {
                    quote! {}
                } else {
                    quote! { #return_ident }
                };

                quote! {
                    {
                        #dim_chain_tokens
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
                .map(|s| synthesize_scoped(s, ctx_name, &unwrap_step))
                .unwrap_or_default();

            let elem_pat = if let Some(s) = scoped {
                let basis_name = &s.basis;
                let scoped_name = &s.name;
                quote! { (#basis_name, #scoped_name) }
            } else {
                quote! { #dim_name }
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

            if fallible {
                quote! {
                    {
                        #dim_chain_tokens
                        #scoped_tokens
                        #fold_tokens
                        let __vec = #ctx_name.collect(__out)?;
                        let ( #(#singleton_names,)* ) = __vec.into_iter().next().ok_or_else(|| {
                            ::anyhow::anyhow!("mvar pipeline produced no elements")
                        })?;
                        ::core::result::Result::Ok(#return_expr_tokens)
                    }
                }
            } else {
                let return_tokens = if matches!(sig.output, syn::ReturnType::Default) {
                    quote! {}
                } else {
                    return_expr_tokens
                };

                quote! {
                    {
                        #dim_chain_tokens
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
            if fallible {
                quote! {
                    {
                        #dim_chain_tokens
                        let __out = __dim.map_named(&#ctx_name.next_key("map"), |__val| {
                            let #dim_name = __val;
                            #(#effects;)*
                            0u8
                        })?;
                        let _ = #ctx_name.collect(__out)?;
                        #return_expr
                    }
                }
            } else {
                let return_tokens = if matches!(sig.output, syn::ReturnType::Default) {
                    quote! {}
                } else {
                    quote! { #return_expr }
                };

                quote! {
                    {
                        #dim_chain_tokens
                        let __out = __dim.map_named(&#ctx_name.next_key("map"), |__val| {
                            let #dim_name = __val;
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

fn synthesize_scoped_and_filter(
    scoped: Option<&ScopedReduction>,
    dim_name: &syn::Ident,
    ctx_name: &syn::Ident,
    unwrap_step: &TokenStream,
    filter: Option<&Expr>,
) -> (TokenStream, TokenStream, TokenStream, TokenStream) {
    let scoped_tokens = scoped
        .map(|s| synthesize_scoped(s, ctx_name, unwrap_step))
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
        (
            quote! {
                let #dim_name = ::core::clone::Clone::clone(__val);
            },
            quote! {
                let #dim_name = __val;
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
    ctx_name: &syn::Ident,
    unwrap_step: &TokenStream,
) -> TokenStream {
    let basis_name = &scoped.basis;
    let scoped_name = &scoped.name;
    let scoped_init = &scoped.init;
    let add_expr = &scoped.add_expr;

    let filter_tokens = if let Some(pred) = &scoped.filter {
        quote! {
            let __dim = __dim.filter_named(&#ctx_name.next_key("filter"), |__val| {
                let #basis_name = ::core::clone::Clone::clone(__val);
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
                let #basis_name = __val;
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

fn synthesize_dim_chain(program: &MvarProgram, unwrap_step: &TokenStream) -> TokenStream {
    let ctx_name = &program.ctx_name;
    let producer_callee = producer_path(&program.dimension.callee);
    let producer_args = &program.dimension.args;

    let step_tokens = program.steps.iter().map(|step| match step {
        DimStep::FlatMap {
            input_dim,
            callee,
            non_ctx_args,
            ..
        } => {
            let step_producer = producer_path(callee);
            quote! {
                let __dim = __dim.flat_map_named(&#ctx_name.next_key("flat_map"), |__val| {
                    let #input_dim = __val;
                    let __sub_ctx = ::mvar::MvarCtx::new();
                    let __sub_coll = #step_producer(&__sub_ctx, #(#non_ctx_args),*);
                    ::mvar::MvarCtx::collect(&__sub_ctx, __sub_coll)
                        .expect("mvar generator failed")
                })#unwrap_step;
            }
        }
        DimStep::Map {
            input_dim, expr, ..
        } => {
            quote! {
                let __dim = __dim.map_named(&#ctx_name.next_key("map"), |__val| {
                    let #input_dim = __val;
                    #expr
                })#unwrap_step;
            }
        }
    });

    quote! {
        let __dim = #producer_callee(#producer_args);
        #(#step_tokens)*
    }
}

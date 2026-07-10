use crate::analyze::{MvarProgram, ProgramKind};
use crate::naming::producer_path;
use proc_macro2::TokenStream;
use quote::quote;
use syn::Signature;

pub fn synthesize(program: &MvarProgram, sig: &Signature, fallible: bool) -> TokenStream {
    let ctx_name = &program.ctx_name;
    let dim_name = &program.dimension.name;

    let producer_callee = producer_path(&program.dimension.callee);
    let producer_args = &program.dimension.args;

    match &program.kind {
        ProgramKind::Sum {
            singleton,
            filter,
            return_ident,
            ..
        } => {
            let singleton_name = &singleton.name;

            let filter_tokens = if let Some(predicate) = filter {
                quote! {
                    let __dim = __dim.filter(|__val| {
                        let #dim_name = ::core::clone::Clone::clone(__val);
                        #predicate
                    });
                }
            } else {
                TokenStream::new()
            };

            if fallible {
                quote! {
                    {
                        let __dim = #producer_callee(#producer_args);
                        #filter_tokens
                        let __out = __dim.sum_globally();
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
                        let __dim = #producer_callee(#producer_args);
                        #filter_tokens
                        let __out = __dim.sum_globally();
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
        ProgramKind::Foreach {
            effects,
            return_expr,
        } => {
            if fallible {
                quote! {
                    {
                        let __dim = #producer_callee(#producer_args);
                        let __out = __dim.map(|__val| {
                            let #dim_name = ::core::clone::Clone::clone(__val);
                            #(#effects;)*
                            ()
                        });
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
                        let __dim = #producer_callee(#producer_args);
                        let __out = __dim.map(|__val| {
                            let #dim_name = ::core::clone::Clone::clone(__val);
                            #(#effects;)*
                            ()
                        });
                        let _ = #ctx_name.collect(__out).expect("mvar pipeline failed");
                        #return_tokens
                    }
                }
            }
        }
    }
}

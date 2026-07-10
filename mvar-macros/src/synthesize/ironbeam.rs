use crate::analyze::MvarProgram;
use crate::naming::producer_path;
use proc_macro2::TokenStream;
use quote::quote;
use syn::Signature;

pub fn synthesize(program: &MvarProgram, sig: &Signature) -> TokenStream {
    let ctx_name = &program.ctx_name;
    let dim_name = &program.dimension.name;
    let singleton_name = &program.singleton.name;
    let return_ident = &program.return_ident;

    let producer_callee = producer_path(&program.dimension.callee);
    let producer_args = &program.dimension.args;

    let filter_tokens = if let Some(predicate) = &program.filter {
        quote! {
            let __dim = __dim.filter(|__val| {
                let #dim_name = ::core::clone::Clone::clone(__val);
                #predicate
            });
        }
    } else {
        TokenStream::new()
    };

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

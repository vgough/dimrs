use crate::analyze::{Constructor, MvarProgram};
use proc_macro2::TokenStream;
use quote::quote;
use syn::Signature;

pub fn synthesize(program: &MvarProgram, sig: &Signature) -> TokenStream {
    let ctx_name = &program.ctx_name;
    let dim_name = &program.dimension.name;
    let singleton_name = &program.singleton.name;
    let return_ident = &program.return_ident;

    let Constructor::Range { min, max } = &program.dimension.constructor;

    let filter_tokens = if let Some(predicate) = &program.filter {
        quote! {
            let __dim = __dim.filter(|__val: &i64| {
                let #dim_name = *__val;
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
            let p = ::ironbeam::Pipeline::default();
            let __dim = ::ironbeam::from_vec(&p, (#min..#max).collect::<::std::vec::Vec<i64>>());
            #filter_tokens
            let __out = __dim.sum_globally();
            let __vec = #ctx_name.collect(__out).expect("mvar pipeline failed");
            let #singleton_name = __vec[0];
            #return_tokens
        }
    }
}

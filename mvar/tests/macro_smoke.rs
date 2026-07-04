use mvar::{bind, mvar, mvar_fn, registry, MvarCtx};

#[mvar_fn]
fn range(_ctx: &MvarCtx, start: i32, end: i32) -> std::ops::Range<i32> {
    start..end
}

#[mvar]
fn example(ctx: &MvarCtx) {
    let name = ctx.function_name().expect("function_name set by mvar_impl");
    assert!(
        name.ends_with("::example"),
        "expected registry key ending in '::example', got {name:?}"
    );
    let _x = range(ctx, 0, 5);
}

#[test]
fn macros_compile() {
    let ctx = MvarCtx::new();
    assert_eq!(ctx.function_name(), None);

    let example = bind!(example);
    example(&ctx);
}

#[test]
fn example_is_registered() {
    let name = concat!(module_path!(), "::example");
    let _example = bind!(example);
    assert!(registry::get_function(name).is_some());
    assert!(registry::list_functions().contains(&name));
}

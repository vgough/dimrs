use mvar::{bind, mvar, range, registry, singleton, MvarCtx};

#[mvar]
fn example(ctx: &MvarCtx, min: i64, max: i64) -> i64 {
    let i = range(ctx, min, max);
    let mut total = singleton(0);
    if i > 0 {
        total += i;
    }
    total
}

#[test]
fn macros_compile() {
    let ctx = MvarCtx::new();
    assert_eq!(ctx.function_name(), None);

    let example = bind!(example);
    assert_eq!(example(&ctx, 1, 4), 6);
}

#[test]
fn enter_function_sets_name() {
    let ctx = MvarCtx::new();
    let example = bind!(example);
    let _ = example(&ctx, 1, 4);
    assert_eq!(
        ctx.function_name(),
        Some(concat!(module_path!(), "::example"))
    );
}

#[test]
fn example_is_registered() {
    let name = concat!(module_path!(), "::example");
    let _example = bind!(example);
    assert!(registry::get_function(name).is_some());
    assert!(registry::list_functions().contains(&name));
}

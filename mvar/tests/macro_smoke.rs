use mvar::{bind, mvar, mvar_entry, range, registry, singleton, MvarCtx};

#[mvar_entry]
fn example(ctx: &MvarCtx, min: i64, max: i64) -> i64 {
    let i = range(ctx, min, max);
    let mut total = singleton(0);
    if i > 0 {
        total += i;
    }
    total
}

#[test]
fn entry_runs_pipeline_directly() {
    let ctx = MvarCtx::new();
    assert_eq!(ctx.function_name(), None);
    assert_eq!(example(&ctx, 1, 4), 6);
}

#[test]
fn enter_function_sets_name() {
    let ctx = MvarCtx::new();
    let _ = example(&ctx, 1, 4);
    assert_eq!(
        ctx.function_name(),
        Some(concat!(module_path!(), "::example"))
    );
}

#[test]
fn example_is_registered() {
    let name = concat!(module_path!(), "::example");
    let _ = example(&MvarCtx::new(), 1, 2);
    assert!(registry::get_function(name).is_some());
    assert!(registry::list_functions().contains(&name));
}

#[mvar]
fn bound_example(ctx: &MvarCtx, min: i64, max: i64) -> i64 {
    let i = range(ctx, min, max);
    let mut total = singleton(0);
    total += i;
    total
}

#[test]
fn bind_still_works_for_mvar() {
    let bound = bind!(bound_example);
    let ctx = MvarCtx::new();
    assert_eq!(bound(&ctx, 1, 4), 6);
}

#[test]
fn bind_also_works_for_mvar_entry() {
    let bound = bind!(example);
    let ctx = MvarCtx::new();
    assert_eq!(bound(&ctx, 1, 4), 6);
}

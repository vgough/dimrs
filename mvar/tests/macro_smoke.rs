use mvar::{bind, mvar, mvar_entry, range, scoped, MvarCtx, Recipe};

#[mvar_entry]
fn example(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<i64> {
    let i = range(ctx, min, max);
    let mut total = scoped(&(min, max), 0);
    if i > 0 {
        total += i;
    }
    total
}

#[test]
fn entry_runs_pipeline_directly() {
    let ctx = MvarCtx::new();
    assert_eq!(ctx.function_name(), None);
    assert_eq!(example(&ctx, 1, 4).unwrap(), 6);
}

#[test]
fn enter_function_sets_name() {
    let ctx = MvarCtx::new();
    let _ = example(&ctx, 1, 4).unwrap();
    assert_eq!(
        ctx.function_name(),
        Some(concat!(module_path!(), "::example"))
    );
}

#[mvar]
fn bound_example(ctx: &MvarCtx, min: i64, max: i64) -> i64 {
    let i = range(ctx, min, max);
    let mut total = scoped(&(min, max), 0);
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
    assert_eq!(bound(&ctx, 1, 4).unwrap(), 6);
}

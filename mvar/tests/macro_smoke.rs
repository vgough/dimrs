use mvar::{mvar, mvar_fn, MvarCtx};

#[mvar_fn]
fn range(_ctx: &MvarCtx, start: i32, end: i32) -> std::ops::Range<i32> {
    start..end
}

#[mvar]
fn example(ctx: &MvarCtx) {
    let _x = range(ctx, 0, 5);
}

#[test]
fn macros_compile() {
    let _ctx = MvarCtx::new();
    example(&_ctx);
}

use mvar::{bind, mvar, range, singleton, MvarCtx};

#[mvar]
fn sum(ctx: &MvarCtx, min: i64, max: i64) -> i64 {
    let i = range(ctx, min, max);
    let mut total = singleton(0);
    if i > 0 {
        total += i;
    }
    total
}

#[test]
fn sum_range_is_correct() {
    let sum = bind!(sum);
    let ctx = MvarCtx::new();
    assert_eq!(sum(&ctx, 1, 11), 55);
}

#[test]
fn sum_empty_range_is_zero() {
    let sum = bind!(sum);
    let ctx = MvarCtx::new();
    assert_eq!(sum(&ctx, 5, 5), 0);
}

#[test]
fn sum_without_positive_values_is_zero() {
    let sum = bind!(sum);
    let ctx = MvarCtx::new();
    assert_eq!(sum(&ctx, -3, 1), 0);
}

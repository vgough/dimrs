use mvar::{mvar_entry, range, singleton, MvarCtx};

#[mvar_entry]
fn sum(ctx: &MvarCtx, min: i64, max: i64) -> anyhow::Result<i64> {
    let i = range(ctx, min, max);
    let mut total = singleton(0);
    if i > 0 {
        total += i;
    }
    Ok(total)
}

#[test]
fn sum_range_is_correct() {
    let ctx = MvarCtx::new();
    assert_eq!(sum(&ctx, 1, 11).unwrap(), 55);
}

#[test]
fn sum_empty_range_is_zero() {
    let ctx = MvarCtx::new();
    assert_eq!(sum(&ctx, 5, 5).unwrap(), 0);
}

#[test]
fn sum_without_positive_values_is_zero() {
    let ctx = MvarCtx::new();
    assert_eq!(sum(&ctx, -3, 1).unwrap(), 0);
}

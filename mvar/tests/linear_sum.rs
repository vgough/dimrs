use mvar::{from_seq, mvar_entry, range, MvarCtx, Recipe};

#[mvar_entry]
fn sum(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<i64> {
    let i = range(ctx, min, max);
    #[scoped(min, max)]
    let mut total: i64;
    if i > 0 {
        total += i;
    }
    total
}

#[mvar_entry]
fn sum_chained(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<i64> {
    let i = range(ctx, min, max);
    let j = from_seq(ctx, [i, i * 10]);
    let j = j + 1;
    #[scoped(min, max)]
    let mut total: i64;
    if j > 0 {
        total += j;
    }
    total
}

#[mvar_entry]
fn sum_ctx_only(ctx: &MvarCtx) -> Recipe<i64> {
    let i = range(ctx, 1, 6);
    #[scoped(ctx)]
    let mut total: i64;
    total += i;
    total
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

#[test]
fn sum_chained_and_mapped_dimensions() {
    let ctx = MvarCtx::new();
    // i = 1 -> j in [1, 10] -> mapped [2, 11] = 13
    // i = 2 -> j in [2, 20] -> mapped [3, 21] = 24
    // total = 37
    assert_eq!(sum_chained(&ctx, 1, 3).unwrap(), 37);
}

#[test]
fn sum_scoped_to_ctx_only() {
    let ctx = MvarCtx::new();
    assert_eq!(sum_ctx_only(&ctx).unwrap(), 15);
}

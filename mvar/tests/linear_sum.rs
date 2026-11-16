use mvar::{from_seq, mvar_entry, range, singleton, MvarCtx};

#[mvar_entry]
fn sum(ctx: &MvarCtx, min: i64, max: i64) -> anyhow::Result<i64> {
    let i = range(ctx, min, max);
    let mut total = singleton(0);
    if i > 0 {
        total += i;
    }
    Ok(total)
}

#[mvar_entry]
fn sum_chained(ctx: &MvarCtx, min: i64, max: i64) -> anyhow::Result<i64> {
    let i = range(ctx, min, max);
    let j = from_seq(ctx, [i, i * 10]);
    let j = j + 1;
    let mut total = singleton(0);
    if j > 0 {
        total += j;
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

#[test]
fn sum_chained_and_mapped_dimensions() {
    let ctx = MvarCtx::new();
    // i = 1 -> j in [1, 10] -> mapped [2, 11] = 13
    // i = 2 -> j in [2, 20] -> mapped [3, 21] = 24
    // total = 37
    assert_eq!(sum_chained(&ctx, 1, 3).unwrap(), 37);
}

use mvar::{bind, mvar, range, singleton, MvarCtx};

fn main() {
    let sum = bind!(sum);
    let ctx = MvarCtx::new();
    let total = sum(&ctx, 1, 11);
    println!("sum = {total}");
}

#[mvar]
fn sum(ctx: &MvarCtx, min: i64, max: i64) -> i64 {
    let i = range(ctx, min, max);
    let mut total = singleton(0);
    total += i;
    total
}

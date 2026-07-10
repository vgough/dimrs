use mvar::{mvar_entry, range, singleton, MvarCtx};

fn main() -> anyhow::Result<()> {
    let ctx = MvarCtx::new();

    printall(&ctx, 1, 10)?;
    println!("--------------------------------");

    let total = sum(&ctx, 1, 11)?;
    println!("sum = {total}");
    Ok(())
}

#[mvar_entry]
fn sum(ctx: &MvarCtx, min: i64, max: i64) -> anyhow::Result<i64> {
    let i = range(ctx, min, max);
    let mut total = singleton(0);
    total += i;
    Ok(total)
}

#[mvar_entry]
fn printall(ctx: &MvarCtx, min: i64, max: i64) -> anyhow::Result<()> {
    let i = range(ctx, min, max);
    println!("i = {i}");
    Ok(())
}

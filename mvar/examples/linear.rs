use mvar::{mvar_entry, range, scoped, MvarCtx, Recipe};

fn main() -> anyhow::Result<()> {
    let ctx = MvarCtx::new();

    printall(&ctx, 1, 10).run()?;
    println!("--------------------------------");

    let total = sum(&ctx, 1, 11).run()?;
    println!("sum = {total}");
    Ok(())
}

#[mvar_entry]
fn sum(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<i64> {
    let i = range(ctx, min, max);
    let mut total = scoped(&(min, max), 0);
    total += i;
    total
}

#[mvar_entry]
fn printall(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<()> {
    let i = range(ctx, min, max);
    println!("i = {i}");
}

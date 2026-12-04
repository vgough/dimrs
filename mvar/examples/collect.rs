//! Simple map, filter, and collect example.
//!
//! ```bash
//! cargo run --example collect
//! ```

use mvar::{from_seq, mvar_entry, scoped, MvarCtx, Recipe};

fn main() -> anyhow::Result<()> {
    let ctx = MvarCtx::new();
    let result = double_large(&ctx, vec![1_i32, 2, 3, 4]).run()?;

    println!("{result:?}");
    assert_eq!(result, vec![6, 8]);
    Ok(())
}

#[mvar_entry]
fn double_large(ctx: &MvarCtx, numbers: Vec<i32>) -> Recipe<Vec<i32>> {
    let value = from_seq(ctx, numbers);
    let value = value * 2;
    let mut result = scoped(&numbers, Vec::new());
    if value > 4 {
        result.push(value);
    }
    result
}

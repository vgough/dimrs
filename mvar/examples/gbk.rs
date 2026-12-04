//! Simple join example.
//!
//! ```bash
//! cargo run --example gbk
//! ```

use mvar::{from_seq, mvar_entry, scoped, select, MvarCtx, Recipe};

fn main() -> anyhow::Result<()> {
    let ctx = MvarCtx::new();

    let users = vec![
        ("user1".to_string(), "Alice".to_string()),
        ("user2".to_string(), "Bob".to_string()),
        ("user3".to_string(), "Charlie".to_string()),
    ];
    let orders = vec![
        ("user1".to_string(), 100_u32),
        ("user1".to_string(), 200),
        ("user2".to_string(), 150),
    ];
    let matches = join(&ctx, users, orders).run()?;
    println!("matches = {matches}");
    assert_eq!(matches, 3);
    Ok(())
}

#[mvar_entry]
fn join(ctx: &MvarCtx, users: Vec<(String, String)>, orders: Vec<(String, u32)>) -> Recipe<u64> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    select(user.0 == order.0); // inner join of two required variables
    println!("{user:?} {order:?}");

    let mut count = scoped(&(users, orders), 0);
    count += 1;
    count
}

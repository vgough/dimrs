//! Inner, left, right, and full outer join example using `select` and `#[or_default]`.
//!
//! ```bash
//! cargo run --example select
//! ```

use mvar::{from_seq, mvar_entry, select, MvarCtx, Recipe};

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
        ("user4".to_string(), 999),
    ];

    let mut inner = inner_join(&ctx, users.clone(), orders.clone()).run()?;
    inner.sort();
    println!("inner = {inner:?}");
    assert_eq!(
        inner,
        vec![
            ("Alice".to_string(), 100),
            ("Alice".to_string(), 200),
            ("Bob".to_string(), 150),
        ]
    );

    let mut left = left_join(&ctx, users.clone(), orders.clone()).run()?;
    left.sort();
    println!("left  = {left:?}");
    assert_eq!(
        left,
        vec![
            ("Alice".to_string(), 100),
            ("Alice".to_string(), 200),
            ("Bob".to_string(), 150),
            ("Charlie".to_string(), 0),
        ]
    );

    let mut right = right_join(&ctx, users.clone(), orders.clone()).run()?;
    right.sort();
    println!("right = {right:?}");
    assert_eq!(
        right,
        vec![
            ("".to_string(), 999),
            ("Alice".to_string(), 100),
            ("Alice".to_string(), 200),
            ("Bob".to_string(), 150),
        ]
    );

    let mut full = full_join(&ctx, users, orders).run()?;
    full.sort();
    println!("full  = {full:?}");
    assert_eq!(
        full,
        vec![
            ("".to_string(), 999),
            ("Alice".to_string(), 100),
            ("Alice".to_string(), 200),
            ("Bob".to_string(), 150),
            ("Charlie".to_string(), 0),
        ]
    );

    Ok(())
}

#[mvar_entry]
fn inner_join(
    ctx: &MvarCtx,
    users: Vec<(String, String)>,
    orders: Vec<(String, u32)>,
) -> Recipe<Vec<(String, u32)>> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    select(user.0 == order.0);

    #[reduce]
    let mut out: Vec<(String, u32)>;
    out.push((user.1, order.1));
    out
}

#[mvar_entry]
fn left_join(
    ctx: &MvarCtx,
    users: Vec<(String, String)>,
    orders: Vec<(String, u32)>,
) -> Recipe<Vec<(String, u32)>> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    #[or_default(order)]
    select(user.0 == order.0);

    #[reduce]
    let mut out: Vec<(String, u32)>;
    out.push((user.1, order.1));
    out
}

#[mvar_entry]
fn right_join(
    ctx: &MvarCtx,
    users: Vec<(String, String)>,
    orders: Vec<(String, u32)>,
) -> Recipe<Vec<(String, u32)>> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    #[or_default(user)]
    select(user.0 == order.0);

    #[reduce]
    let mut out: Vec<(String, u32)>;
    out.push((user.1, order.1));
    out
}

#[mvar_entry]
fn full_join(
    ctx: &MvarCtx,
    users: Vec<(String, String)>,
    orders: Vec<(String, u32)>,
) -> Recipe<Vec<(String, u32)>> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    #[or_default(user, order)]
    select(user.0 == order.0);

    #[reduce]
    let mut out: Vec<(String, u32)>;
    out.push((user.1, order.1));
    out
}

#[test]
fn run_select_example() {
    main().unwrap();
}

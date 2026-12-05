use mvar::{bind, from_seq, mvar, mvar_entry, select, ExecutionMode, MvarCtx, Recipe};

#[mvar_entry]
fn join_users_orders(
    ctx: &MvarCtx,
    users: Vec<(String, String)>,
    orders: Vec<(String, u32)>,
) -> Recipe<Vec<(String, u32)>> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    select(user.0 == order.0);

    #[scoped(users, orders)]
    let mut out: Vec<(String, u32)>;
    out.push((user.1, order.1));
    out
}

#[mvar_entry]
fn join_and_sum(
    ctx: &MvarCtx,
    users: Vec<(String, String)>,
    orders: Vec<(String, u32)>,
) -> Recipe<u32> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    select(user.0 == order.0);

    #[scoped(users, orders)]
    let mut total: u32;
    total += order.1;
    total
}

#[mvar_entry]
fn join_with_filter_and_conjunction(
    ctx: &MvarCtx,
    users: Vec<(String, String)>,
    orders: Vec<(String, u32)>,
) -> Recipe<Vec<(String, u32)>> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    select(user.0 == order.0 && order.1 >= 150);

    #[scoped(users, orders)]
    let mut out: Vec<(String, u32)>;
    out.push((user.1, order.1));
    out
}

#[mvar_entry]
fn join_three_way(
    ctx: &MvarCtx,
    users: Vec<(u32, String)>,
    orders: Vec<(u32, String)>,
    prices: Vec<(String, u32)>,
) -> Recipe<Vec<(String, String, u32)>> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    let price = from_seq(ctx, prices);
    select(user.0 == order.0);
    select(order.1 == price.0);

    #[scoped(users, orders, prices)]
    let mut out: Vec<(String, String, u32)>;
    out.push((user.1, order.1, price.1));
    out
}

#[mvar_entry]
fn join_three_way_single_select(
    ctx: &MvarCtx,
    users: Vec<(u32, String)>,
    orders: Vec<(u32, String)>,
    prices: Vec<(String, u32)>,
) -> Recipe<Vec<(String, String, u32)>> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    let price = from_seq(ctx, prices);
    select(user.0 == order.0 && order.1 == price.0);

    #[scoped(users, orders, prices)]
    let mut out: Vec<(String, String, u32)>;
    out.push((user.1, order.1, price.1));
    out
}

#[mvar_entry]
fn join_with_scoped_reduction(
    ctx: &MvarCtx,
    users: Vec<(String, String)>,
    orders: Vec<(String, u32)>,
) -> Recipe<Vec<(String, u32)>> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    select(user.0 == order.0);

    #[scoped(user)]
    let mut spent: u32;
    spent += order.1;

    #[scoped(users, orders)]
    let mut out: Vec<(String, u32)>;
    out.push((user.1, spent));
    out
}

#[mvar_entry]
fn select_single_dimension_filter(ctx: &MvarCtx, values: Vec<i32>) -> Recipe<Vec<i32>> {
    let v = from_seq(ctx, values);
    select(v > 2);
    #[scoped(values)]
    let mut out: Vec<i32>;
    out.push(v * 10);
    out
}

#[mvar]
fn bound_join(
    ctx: &MvarCtx,
    users: Vec<(String, String)>,
    orders: Vec<(String, u32)>,
) -> Vec<(String, u32)> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    select(user.0 == order.0);

    #[scoped(users, orders)]
    let mut out: Vec<(String, u32)>;
    out.push((user.1, order.1));
    out
}

#[mvar_entry]
fn join_inspect_and_count(
    ctx: &MvarCtx,
    users: Vec<(String, String)>,
    orders: Vec<(String, u32)>,
) -> Recipe<u64> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    select(user.0 == order.0);
    assert_eq!(user.0, order.0);

    #[scoped(users, orders)]
    let mut count: u64;
    count += 1;
    count
}

fn sample_users() -> Vec<(String, String)> {
    vec![
        ("user1".to_string(), "Alice".to_string()),
        ("user2".to_string(), "Bob".to_string()),
        ("user3".to_string(), "Charlie".to_string()),
    ]
}

fn sample_orders() -> Vec<(String, u32)> {
    vec![
        ("user1".to_string(), 100),
        ("user1".to_string(), 200),
        ("user2".to_string(), 150),
        ("user4".to_string(), 999),
    ]
}

#[test]
fn inner_join_collect_seq_and_par() {
    let expected = vec![
        ("Alice".to_string(), 100),
        ("Alice".to_string(), 200),
        ("Bob".to_string(), 150),
    ];

    let seq_ctx = MvarCtx::with_mode(ExecutionMode::Sequential);
    let mut seq = join_users_orders(&seq_ctx, sample_users(), sample_orders()).unwrap();
    seq.sort();
    assert_eq!(seq, expected);

    let par_ctx = MvarCtx::with_mode(ExecutionMode::Parallel);
    let mut par = join_users_orders(&par_ctx, sample_users(), sample_orders()).unwrap();
    par.sort();
    assert_eq!(par, expected);
}

#[test]
fn inner_join_sum() {
    let ctx = MvarCtx::new();
    // Alice: 100 + 200, Bob: 150 -> 450 (user4 unmatched)
    assert_eq!(
        join_and_sum(&ctx, sample_users(), sample_orders()).unwrap(),
        450
    );
}

#[test]
fn inner_join_empty_when_no_keys_match() {
    let ctx = MvarCtx::new();
    let users = vec![("u1".to_string(), "Alice".to_string())];
    let orders = vec![("u2".to_string(), 50)];
    assert!(join_users_orders(&ctx, users, orders).unwrap().is_empty());
}

#[test]
fn inner_join_with_conjunction_filter() {
    let ctx = MvarCtx::new();
    let mut result =
        join_with_filter_and_conjunction(&ctx, sample_users(), sample_orders()).unwrap();
    result.sort();
    assert_eq!(
        result,
        vec![("Alice".to_string(), 200), ("Bob".to_string(), 150)]
    );
}

#[test]
fn three_way_chained_join() {
    let ctx = MvarCtx::new();
    let users = vec![(1, "Alice".to_string()), (2, "Bob".to_string())];
    let orders = vec![
        (1, "apple".to_string()),
        (1, "banana".to_string()),
        (2, "apple".to_string()),
        (3, "cherry".to_string()),
    ];
    let prices = vec![("apple".to_string(), 3), ("banana".to_string(), 5)];
    let expected = vec![
        ("Alice".to_string(), "apple".to_string(), 3),
        ("Alice".to_string(), "banana".to_string(), 5),
        ("Bob".to_string(), "apple".to_string(), 3),
    ];

    let mut r1 = join_three_way(&ctx, users.clone(), orders.clone(), prices.clone()).unwrap();
    r1.sort();
    assert_eq!(r1, expected);

    let mut r2 = join_three_way_single_select(&ctx, users, orders, prices).unwrap();
    r2.sort();
    assert_eq!(r2, expected);
}

#[test]
fn inner_join_followed_by_scoped_reduction() {
    let ctx = MvarCtx::new();
    let mut result = join_with_scoped_reduction(&ctx, sample_users(), sample_orders()).unwrap();
    result.sort();
    assert_eq!(
        result,
        vec![("Alice".to_string(), 300), ("Bob".to_string(), 150)]
    );
}

#[test]
fn select_filters_single_dimension() {
    let ctx = MvarCtx::new();
    let result = select_single_dimension_filter(&ctx, vec![1, 2, 3, 4]).unwrap();
    assert_eq!(result, vec![30, 40]);
}

#[test]
fn inner_join_works_with_mvar_bind() {
    let bound = bind!(bound_join);
    let ctx = MvarCtx::new();
    let mut result = bound(&ctx, sample_users(), sample_orders());
    result.sort();
    assert_eq!(
        result,
        vec![
            ("Alice".to_string(), 100),
            ("Alice".to_string(), 200),
            ("Bob".to_string(), 150),
        ]
    );
}

#[test]
fn inner_join_supports_side_effect_before_scoped_reduction() {
    let ctx = MvarCtx::new();
    assert_eq!(
        join_inspect_and_count(&ctx, sample_users(), sample_orders()).unwrap(),
        3
    );
}

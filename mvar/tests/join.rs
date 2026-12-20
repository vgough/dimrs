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

#[mvar_entry]
fn left_join_users_orders(
    ctx: &MvarCtx,
    users: Vec<(String, String)>,
    orders: Vec<(String, u32)>,
) -> Recipe<Vec<(String, u32)>> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    #[or_default(order)]
    select(user.0 == order.0);

    #[scoped(users, orders)]
    let mut out: Vec<(String, u32)>;
    out.push((user.1, order.1));
    out
}

#[mvar_entry]
fn right_join_users_orders(
    ctx: &MvarCtx,
    users: Vec<(String, String)>,
    orders: Vec<(String, u32)>,
) -> Recipe<Vec<(String, u32)>> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    #[or_default(user)]
    select(user.0 == order.0);

    #[scoped(users, orders)]
    let mut out: Vec<(String, u32)>;
    out.push((user.1, order.1));
    out
}

#[mvar_entry]
fn left_join_swapped_operands(
    ctx: &MvarCtx,
    users: Vec<(String, String)>,
    orders: Vec<(String, u32)>,
) -> Recipe<Vec<(String, u32)>> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    #[or_default(order)]
    select(order.0 == user.0);

    #[scoped(users, orders)]
    let mut out: Vec<(String, u32)>;
    out.push((user.1, order.1));
    out
}

#[mvar_entry]
fn full_join_users_orders(
    ctx: &MvarCtx,
    users: Vec<(String, String)>,
    orders: Vec<(String, u32)>,
) -> Recipe<Vec<(String, u32)>> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    #[or_default(user, order)]
    select(user.0 == order.0);

    #[scoped(users, orders)]
    let mut out: Vec<(String, u32)>;
    out.push((user.1, order.1));
    out
}

#[mvar_entry]
fn left_join_scoped_sum(
    ctx: &MvarCtx,
    users: Vec<(String, String)>,
    orders: Vec<(String, u32)>,
) -> Recipe<Vec<(String, u32)>> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    #[or_default(order)]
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
fn three_way_left_joins(
    ctx: &MvarCtx,
    users: Vec<(u32, String)>,
    orders: Vec<(u32, String)>,
    prices: Vec<(String, u32)>,
) -> Recipe<Vec<(String, String, u32)>> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    let price = from_seq(ctx, prices);
    #[or_default(order, price)]
    select(user.0 == order.0 && order.1 == price.0);

    #[scoped(users, orders, prices)]
    let mut out: Vec<(String, String, u32)>;
    out.push((user.1, order.1, price.1));
    out
}

#[mvar_entry]
fn three_way_inner_then_left(
    ctx: &MvarCtx,
    users: Vec<(u32, String)>,
    orders: Vec<(u32, String)>,
    prices: Vec<(String, u32)>,
) -> Recipe<Vec<(String, String, u32)>> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    let price = from_seq(ctx, prices);
    #[or_default(price)]
    select(user.0 == order.0 && order.1 == price.0);

    #[scoped(users, orders, prices)]
    let mut out: Vec<(String, String, u32)>;
    out.push((user.1, order.1, price.1));
    out
}

#[mvar_entry]
fn three_way_full_then_right(
    ctx: &MvarCtx,
    users: Vec<(u32, String)>,
    orders: Vec<(u32, String)>,
    prices: Vec<(String, u32)>,
) -> Recipe<Vec<(String, String, u32)>> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    let price = from_seq(ctx, prices);
    #[or_default(user, order)]
    select(user.0 == order.0 && order.1 == price.0);

    #[scoped(users, orders, prices)]
    let mut out: Vec<(String, String, u32)>;
    out.push((user.1, order.1, price.1));
    out
}

#[mvar_entry]
fn two_step_default_joined_stream(
    ctx: &MvarCtx,
    users: Vec<(u32, String)>,
    orders: Vec<(u32, String)>,
    prices: Vec<(String, u32)>,
) -> Recipe<Vec<(String, String, u32)>> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    let price = from_seq(ctx, prices);
    select(user.0 == order.0);
    #[or_default(user, order)]
    select(order.1 == price.0);

    #[scoped(users, orders, prices)]
    let mut out: Vec<(String, String, u32)>;
    out.push((user.1, order.1, price.1));
    out
}

#[mvar_entry]
fn composite_key_left_join(
    ctx: &MvarCtx,
    users: Vec<(String, String, String)>,
    orders: Vec<(String, String, u32)>,
) -> Recipe<Vec<(String, u32)>> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    #[or_default(order)]
    select(user.0 == order.0 && user.1 == order.1);

    #[scoped(users, orders)]
    let mut out: Vec<(String, u32)>;
    out.push((user.2, order.2));
    out
}

#[mvar_entry]
fn composite_key_left_join_flipped(
    ctx: &MvarCtx,
    users: Vec<(String, String, String)>,
    orders: Vec<(String, String, u32)>,
) -> Recipe<Vec<(String, u32)>> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    #[or_default(order)]
    select(user.0 == order.0 && order.1 == user.1);

    #[scoped(users, orders)]
    let mut out: Vec<(String, u32)>;
    out.push((user.2, order.2));
    out
}

#[mvar_entry]
fn foreach_left_join(
    ctx: &MvarCtx,
    users: Vec<(String, String)>,
    orders: Vec<(String, u32)>,
) -> Recipe<()> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    #[or_default(order)]
    select(user.0 == order.0);
    assert!(!user.1.is_empty() || order.1 == 0);
}

#[mvar]
fn bound_left_join(
    ctx: &MvarCtx,
    users: Vec<(String, String)>,
    orders: Vec<(String, u32)>,
) -> Vec<(String, u32)> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    #[or_default(order)]
    select(user.0 == order.0);

    #[scoped(users, orders)]
    let mut out: Vec<(String, u32)>;
    out.push((user.1, order.1));
    out
}

#[test]
fn left_join_seq_and_par() {
    let expected = vec![
        ("Alice".to_string(), 100),
        ("Alice".to_string(), 200),
        ("Bob".to_string(), 150),
        ("Charlie".to_string(), 0),
    ];

    let seq_ctx = MvarCtx::with_mode(ExecutionMode::Sequential);
    let mut seq = left_join_users_orders(&seq_ctx, sample_users(), sample_orders()).unwrap();
    seq.sort();
    assert_eq!(seq, expected);

    let par_ctx = MvarCtx::with_mode(ExecutionMode::Parallel);
    let mut par = left_join_users_orders(&par_ctx, sample_users(), sample_orders()).unwrap();
    par.sort();
    assert_eq!(par, expected);
}

#[test]
fn right_join_and_swapped_operands() {
    let ctx = MvarCtx::new();
    let expected_right = vec![
        ("".to_string(), 999),
        ("Alice".to_string(), 100),
        ("Alice".to_string(), 200),
        ("Bob".to_string(), 150),
    ];
    let mut right = right_join_users_orders(&ctx, sample_users(), sample_orders()).unwrap();
    right.sort();
    assert_eq!(right, expected_right);

    let expected_left = vec![
        ("Alice".to_string(), 100),
        ("Alice".to_string(), 200),
        ("Bob".to_string(), 150),
        ("Charlie".to_string(), 0),
    ];
    let mut swapped = left_join_swapped_operands(&ctx, sample_users(), sample_orders()).unwrap();
    swapped.sort();
    assert_eq!(swapped, expected_left);
}

#[test]
fn full_outer_join() {
    let expected = vec![
        ("".to_string(), 999),
        ("Alice".to_string(), 100),
        ("Alice".to_string(), 200),
        ("Bob".to_string(), 150),
        ("Charlie".to_string(), 0),
    ];

    let seq_ctx = MvarCtx::with_mode(ExecutionMode::Sequential);
    let mut seq = full_join_users_orders(&seq_ctx, sample_users(), sample_orders()).unwrap();
    seq.sort();
    assert_eq!(seq, expected);

    let par_ctx = MvarCtx::with_mode(ExecutionMode::Parallel);
    let mut par = full_join_users_orders(&par_ctx, sample_users(), sample_orders()).unwrap();
    par.sort();
    assert_eq!(par, expected);
}

#[test]
fn outer_joins_handle_empty_inputs_and_duplicates() {
    let ctx = MvarCtx::new();
    let users = vec![
        ("u1".to_string(), "Alice".to_string()),
        ("u2".to_string(), "Bob".to_string()),
    ];
    let orders = vec![("u1".to_string(), 10), ("u1".to_string(), 20)];

    let mut left_empty_right = left_join_users_orders(&ctx, users.clone(), vec![]).unwrap();
    left_empty_right.sort();
    assert_eq!(
        left_empty_right,
        vec![("Alice".to_string(), 0), ("Bob".to_string(), 0)]
    );

    let right_empty_left = right_join_users_orders(&ctx, vec![], orders.clone()).unwrap();
    assert_eq!(
        right_empty_left,
        vec![("".to_string(), 10), ("".to_string(), 20)]
    );

    let mut full_empty_right = full_join_users_orders(&ctx, users.clone(), vec![]).unwrap();
    full_empty_right.sort();
    assert_eq!(
        full_empty_right,
        vec![("Alice".to_string(), 0), ("Bob".to_string(), 0)]
    );

    let mut left_dups = left_join_users_orders(&ctx, users, orders).unwrap();
    left_dups.sort();
    assert_eq!(
        left_dups,
        vec![
            ("Alice".to_string(), 10),
            ("Alice".to_string(), 20),
            ("Bob".to_string(), 0),
        ]
    );
}

#[test]
fn left_join_followed_by_scoped_sum_yields_zero_for_unmatched() {
    let ctx = MvarCtx::new();
    let mut result = left_join_scoped_sum(&ctx, sample_users(), sample_orders()).unwrap();
    result.sort();
    assert_eq!(
        result,
        vec![
            ("Alice".to_string(), 300),
            ("Bob".to_string(), 150),
            ("Charlie".to_string(), 0),
        ]
    );
}

#[test]
fn three_way_and_two_step_outer_joins() {
    let ctx = MvarCtx::new();
    let users = vec![
        (1, "Alice".to_string()),
        (2, "Bob".to_string()),
        (3, "Charlie".to_string()),
    ];
    let orders = vec![
        (1, "apple".to_string()),
        (2, "pear".to_string()),
        (4, "banana".to_string()),
    ];
    let prices = vec![("apple".to_string(), 3), ("cherry".to_string(), 9)];

    let mut left_left = three_way_left_joins(&ctx, users.clone(), orders.clone(), prices.clone())
        .unwrap();
    left_left.sort();
    assert_eq!(
        left_left,
        vec![
            ("Alice".to_string(), "apple".to_string(), 3),
            ("Bob".to_string(), "pear".to_string(), 0),
            ("Charlie".to_string(), "".to_string(), 0),
        ]
    );

    let mut inner_left =
        three_way_inner_then_left(&ctx, users.clone(), orders.clone(), prices.clone()).unwrap();
    inner_left.sort();
    assert_eq!(
        inner_left,
        vec![
            ("Alice".to_string(), "apple".to_string(), 3),
            ("Bob".to_string(), "pear".to_string(), 0),
        ]
    );

    let mut full_right =
        three_way_full_then_right(&ctx, users.clone(), orders.clone(), prices.clone()).unwrap();
    full_right.sort();
    assert_eq!(
        full_right,
        vec![
            ("".to_string(), "".to_string(), 9),
            ("Alice".to_string(), "apple".to_string(), 3),
        ]
    );

    let mut two_step = two_step_default_joined_stream(&ctx, users, orders, prices).unwrap();
    two_step.sort();
    assert_eq!(
        two_step,
        vec![
            ("".to_string(), "".to_string(), 9),
            ("Alice".to_string(), "apple".to_string(), 3),
        ]
    );
}

#[test]
fn composite_key_left_join_with_owned_keys() {
    let ctx = MvarCtx::new();
    let users = vec![
        ("us".to_string(), "east".to_string(), "Alice".to_string()),
        ("us".to_string(), "west".to_string(), "Bob".to_string()),
        ("eu".to_string(), "west".to_string(), "Charlie".to_string()),
    ];
    let orders = vec![
        ("us".to_string(), "east".to_string(), 50),
        ("us".to_string(), "east".to_string(), 75),
        ("us".to_string(), "south".to_string(), 99),
    ];
    let expected = vec![
        ("Alice".to_string(), 50),
        ("Alice".to_string(), 75),
        ("Bob".to_string(), 0),
        ("Charlie".to_string(), 0),
    ];

    let mut r1 = composite_key_left_join(&ctx, users.clone(), orders.clone()).unwrap();
    r1.sort();
    assert_eq!(r1, expected);

    let mut r2 = composite_key_left_join_flipped(&ctx, users, orders).unwrap();
    r2.sort();
    assert_eq!(r2, expected);
}

#[test]
fn outer_join_works_in_foreach_and_mvar_bind() {
    let ctx = MvarCtx::new();
    foreach_left_join(&ctx, sample_users(), sample_orders()).unwrap();

    let bound = bind!(bound_left_join);
    let mut result = bound(&ctx, sample_users(), sample_orders());
    result.sort();
    assert_eq!(
        result,
        vec![
            ("Alice".to_string(), 100),
            ("Alice".to_string(), 200),
            ("Bob".to_string(), 150),
            ("Charlie".to_string(), 0),
        ]
    );
}

#[test]
fn explain_reports_outer_join_stage_names() {
    let ctx = MvarCtx::new();
    let left_plan = left_join_users_orders(&ctx, sample_users(), sample_orders())
        .explain()
        .unwrap();
    assert!(
        left_plan.contains("join_left"),
        "expected join_left in plan:\n{left_plan}"
    );

    let right_plan = right_join_users_orders(&ctx, sample_users(), sample_orders())
        .explain()
        .unwrap();
    assert!(
        right_plan.contains("join_right"),
        "expected join_right in plan:\n{right_plan}"
    );

    let full_plan = full_join_users_orders(&ctx, sample_users(), sample_orders())
        .explain()
        .unwrap();
    assert!(
        full_plan.contains("join_full"),
        "expected join_full in plan:\n{full_plan}"
    );
}

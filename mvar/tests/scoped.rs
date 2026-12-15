use mvar::{bind, from_seq, mvar, mvar_entry, range, ExecutionMode, MvarCtx, Recipe};

#[mvar_entry]
fn typed_default_sum(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<i64> {
    let i = range(ctx, min, max);
    #[scoped(min, max)]
    let mut total: i64;
    total += i;
    total
}

#[mvar_entry]
fn inferred_default_sum(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<i64> {
    let i = range(ctx, min, max);
    #[scoped(min, max)]
    let mut total;
    total += i;
    total
}

#[mvar_entry]
fn typed_override_sum(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<i64> {
    let i = range(ctx, min, max);
    #[scoped(min, max)]
    let mut total: i64 = 100;
    total += i;
    total
}

#[mvar_entry]
fn untyped_override_sum(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<i64> {
    let i = range(ctx, min, max);
    #[scoped(min, max)]
    let mut total = 100;
    total += i;
    total
}

#[mvar_entry]
fn typed_default_collect(ctx: &MvarCtx, numbers: Vec<i32>) -> Recipe<Vec<i32>> {
    let n = from_seq(ctx, numbers);
    #[scoped(numbers)]
    let mut out: Vec<i32>;
    out.push(n * 2);
    out
}

#[mvar_entry]
fn inferred_default_collect(ctx: &MvarCtx, numbers: Vec<i32>) -> Recipe<Vec<i32>> {
    let n = from_seq(ctx, numbers);
    #[scoped(numbers)]
    let mut out: Vec<_>;
    out.push(n * 2);
    out
}

#[mvar_entry]
fn override_collect(ctx: &MvarCtx, numbers: Vec<i32>) -> Recipe<Vec<i32>> {
    let n = from_seq(ctx, numbers);
    #[scoped(numbers)]
    let mut out: Vec<i32> = vec![99];
    out.push(n * 2);
    out
}

#[mvar_entry]
fn keyed_default_and_override(ctx: &MvarCtx, words: Vec<String>) -> Recipe<Vec<(String, i32)>> {
    let word = from_seq(ctx, words);
    #[scoped(word)]
    let mut count: i32 = 10;
    count += 1;

    #[scoped(words)]
    let mut out: Vec<(String, i32)>;
    out.push((word, count));
    out
}

#[mvar_entry]
fn conditional_default_pair(
    ctx: &MvarCtx,
    words: Vec<String>,
) -> Recipe<(String, i32)> {
    let word = from_seq(ctx, words);
    #[scoped(word)]
    let mut count: i32;
    count += 1;

    #[scoped(words)]
    let mut best: String;
    #[scoped(words)]
    let mut best_count: i32;
    if count > best_count {
        best = word;
        best_count = count;
    }

    (best, best_count)
}

#[mvar_entry]
fn max_negative_override(ctx: &MvarCtx, numbers: Vec<i32>) -> Recipe<i32> {
    let n = from_seq(ctx, numbers);
    #[scoped(numbers)]
    let mut best: i32 = i32::MIN;
    if n > best {
        best = n;
    }
    best
}

#[mvar]
fn bound_default_and_override(ctx: &MvarCtx, min: i64, max: i64) -> i64 {
    let i = range(ctx, min, max);
    #[scoped(min, max)]
    let mut total: i64 = 10;
    total += i;
    total
}

#[mvar]
fn bound_typed_default(ctx: &MvarCtx, min: i64, max: i64) -> i64 {
    let i = range(ctx, min, max);
    #[scoped(min, max)]
    let mut total: i64;
    total += i;
    total
}

#[mvar_entry]
fn bare_scoped_sum(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<i64> {
    let i = range(ctx, min, max);
    #[scoped]
    let mut total: i64;
    total += i;
    total
}

#[mvar_entry]
fn bare_scoped_ctx_only(ctx: &MvarCtx) -> Recipe<i64> {
    let i = range(ctx, 1, 6);
    #[scoped]
    let mut total: i64;
    total += i;
    total
}

#[mvar_entry]
fn bare_scoped_mixed_with_explicit(ctx: &MvarCtx, words: Vec<String>) -> Recipe<(String, i32)> {
    let word = from_seq(ctx, words);
    #[scoped(word)]
    let mut count: i32;
    count += 1;

    #[scoped]
    let mut best: String;
    #[scoped(words)]
    let mut best_count: i32;
    if count > best_count {
        best = word;
        best_count = count;
    }

    (best, best_count)
}

#[mvar]
fn bound_bare_scoped(ctx: &MvarCtx, min: i64, max: i64) -> i64 {
    let i = range(ctx, min, max);
    #[scoped]
    let mut total: i64 = 10;
    total += i;
    total
}

#[test]
fn bare_scoped_is_function_scope() {
    let ctx = MvarCtx::new();
    assert_eq!(bare_scoped_sum(&ctx, 1, 4).unwrap(), 6);
    assert_eq!(bare_scoped_ctx_only(&ctx).unwrap(), 15);
    assert_eq!(bind!(bound_bare_scoped)(&ctx, 1, 4), 16);

    let words = ["a", "b", "a", "c", "a", "b"].map(str::to_string).to_vec();
    assert_eq!(
        bare_scoped_mixed_with_explicit(&ctx, words).unwrap(),
        ("a".to_string(), 3)
    );
}

#[test]
fn sum_default_and_override() {
    let ctx = MvarCtx::new();
    assert_eq!(typed_default_sum(&ctx, 1, 4).unwrap(), 6);
    assert_eq!(inferred_default_sum(&ctx, 1, 4).unwrap(), 6);

    assert_eq!(typed_override_sum(&ctx, 1, 4).unwrap(), 106);
    assert_eq!(typed_override_sum(&ctx, 5, 5).unwrap(), 100);
    assert_eq!(untyped_override_sum(&ctx, 1, 4).unwrap(), 106);
    assert_eq!(untyped_override_sum(&ctx, 5, 5).unwrap(), 100);
}

#[test]
fn collect_default_and_override() {
    let ctx = MvarCtx::new();
    assert_eq!(typed_default_collect(&ctx, vec![1, 2]).unwrap(), vec![2, 4]);
    assert_eq!(
        inferred_default_collect(&ctx, vec![1, 2]).unwrap(),
        vec![2, 4]
    );
    assert_eq!(
        override_collect(&ctx, vec![1, 2]).unwrap(),
        vec![99, 2, 4]
    );
}

#[test]
fn keyed_reduction_override_applies_once_per_key() {
    let ctx = MvarCtx::new();
    let mut res = keyed_default_and_override(
        &ctx,
        vec![
            "a".to_string(),
            "b".to_string(),
            "a".to_string(),
            "a".to_string(),
        ],
    )
    .unwrap();
    res.sort();
    assert_eq!(res, vec![("a".to_string(), 13), ("b".to_string(), 11)]);
}

#[test]
fn conditional_reduce_default_and_override() {
    let seq_ctx = MvarCtx::with_mode(ExecutionMode::Sequential);
    let par_ctx = MvarCtx::with_mode(ExecutionMode::Parallel);

    assert_eq!(
        conditional_default_pair(
            &seq_ctx,
            vec!["x".to_string(), "y".to_string(), "x".to_string()],
        )
        .unwrap(),
        ("x".to_string(), 2)
    );

    assert_eq!(
        max_negative_override(&seq_ctx, vec![-10, -2, -50]).unwrap(),
        -2
    );
    assert_eq!(
        max_negative_override(&par_ctx, vec![-10, -2, -50]).unwrap(),
        -2
    );
}

#[test]
fn mvar_bind_supports_typed_default_and_override() {
    let ctx = MvarCtx::new();
    let default_fn = bind!(bound_typed_default);
    let override_fn = bind!(bound_default_and_override);
    assert_eq!(default_fn(&ctx, 1, 4), 6);
    assert_eq!(override_fn(&ctx, 1, 4), 16);
}

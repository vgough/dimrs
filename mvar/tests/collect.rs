use mvar::{bind, from_seq, mvar, mvar_entry, MvarCtx, Recipe};

#[mvar_entry]
fn double_large(ctx: &MvarCtx, numbers: Vec<i32>) -> Recipe<Vec<i32>> {
    let value = from_seq(ctx, numbers);
    let value = value * 2;
    #[scoped(numbers)]
    let mut result: Vec<i32>;
    if value > 4 {
        result.push(value);
    }
    result
}

#[mvar_entry]
fn double_all(ctx: &MvarCtx, numbers: Vec<i32>) -> Recipe<Vec<i32>> {
    let value = from_seq(ctx, numbers);
    #[scoped(numbers)]
    let mut result: Vec<i32>;
    result.push(value * 2);
    result
}

#[mvar]
fn bound_double_large(ctx: &MvarCtx, numbers: Vec<i32>) -> Vec<i32> {
    let value = from_seq(ctx, numbers);
    let value = value * 2;
    #[scoped(numbers)]
    let mut result: Vec<i32>;
    if value > 4 {
        result.push(value);
    }
    result
}

#[mvar_entry]
fn frequent_words(ctx: &MvarCtx, words: Vec<String>) -> Recipe<Vec<(String, i32)>> {
    let word = from_seq(ctx, words);
    #[scoped(word)]
    let mut count: i32;
    count += 1;

    #[scoped(words)]
    let mut result: Vec<(String, i32)>;
    if count > 1 {
        result.push((word, count));
    }
    result
}

#[test]
fn collect_with_map_and_filter() {
    let ctx = MvarCtx::new();
    let result = double_large(&ctx, vec![1, 2, 3, 4]).unwrap();
    assert_eq!(result, vec![6, 8]);
}

#[test]
fn collect_without_filter() {
    let ctx = MvarCtx::new();
    let result = double_all(&ctx, vec![1, 2, 3]).unwrap();
    assert_eq!(result, vec![2, 4, 6]);
}

#[test]
fn collect_empty_result() {
    let ctx = MvarCtx::new();
    let result = double_large(&ctx, vec![1, 2]).unwrap();
    assert!(result.is_empty());
}

#[test]
fn collect_with_mvar_bind() {
    let bound = bind!(bound_double_large);
    let ctx = MvarCtx::new();
    assert_eq!(bound(&ctx, vec![1, 2, 3, 4]), vec![6, 8]);
}

#[test]
fn collect_with_scoped_reduction() {
    let ctx = MvarCtx::new();
    let mut result = frequent_words(
        &ctx,
        vec![
            "a".to_string(),
            "b".to_string(),
            "a".to_string(),
            "c".to_string(),
            "b".to_string(),
            "a".to_string(),
        ],
    )
    .unwrap();
    result.sort();
    assert_eq!(result, vec![("a".to_string(), 3), ("b".to_string(), 2)]);
}

use mvar::{bind, from_seq, mvar, mvar_entry, ExecutionMode, MvarCtx, Recipe};

fn to_lower(word: String) -> String {
    word.to_lowercase()
}

#[mvar_entry]
fn top_word_from_lines(ctx: &MvarCtx, lines: Vec<String>) -> Recipe<(String, i32)> {
    let line = from_seq(ctx, lines);
    let word = from_seq(ctx, line.split(' ').map(str::to_string));
    let word = to_lower(word);

    #[scoped(word)]
    let mut count: i32;
    if !word.is_empty() {
        count += 1;
    }

    #[scoped(lines)]
    let mut best: String;
    #[scoped(lines)]
    let mut best_count: i32;
    if count > best_count {
        best = word;
        best_count = count;
    }

    (best, best_count)
}

#[mvar]
fn top_word_bound(ctx: &MvarCtx, lines: Vec<String>) -> (String, i32) {
    let line = from_seq(ctx, lines);
    let word = from_seq(ctx, line.split(' ').map(str::to_string));
    let word = to_lower(word);

    #[scoped(word)]
    let mut count: i32;
    if !word.is_empty() {
        count += 1;
    }

    #[scoped(lines)]
    let mut best: String;
    #[scoped(lines)]
    let mut best_count: i32;
    if count > best_count {
        best = word;
        best_count = count;
    }

    (best, best_count)
}

#[mvar_entry]
fn count_repeated_words(ctx: &MvarCtx, lines: Vec<String>) -> Recipe<i32> {
    let line = from_seq(ctx, lines);
    let word = from_seq(ctx, line.split(' ').map(str::to_string));
    let word = to_lower(word);

    #[scoped(word)]
    let mut count: i32;
    if !word.is_empty() {
        count += 1;
    }

    #[scoped(lines)]
    let mut repeated: i32;
    if count > 1 {
        repeated += 1;
    }

    repeated
}

#[test]
fn wordcount_sequential_and_parallel_agree() {
    let lines = vec![
        "Rust mvar rust".to_string(),
        "  RUST   ironbeam  mvar ".to_string(),
        "rust pipeline".to_string(),
    ];

    let seq_ctx = MvarCtx::with_mode(ExecutionMode::Sequential);
    assert_eq!(
        top_word_from_lines(&seq_ctx, lines.clone()).unwrap(),
        ("rust".to_string(), 4)
    );

    let par_ctx = MvarCtx::with_mode(ExecutionMode::Parallel);
    assert_eq!(
        top_word_from_lines(&par_ctx, lines).unwrap(),
        ("rust".to_string(), 4)
    );
}

#[test]
fn wordcount_works_with_mvar_bind() {
    let bound = bind!(top_word_bound);
    let ctx = MvarCtx::new();
    let lines = vec!["alpha beta ALPHA".to_string(), "beta BETA".to_string()];
    assert_eq!(bound(&ctx, lines), ("beta".to_string(), 3));
}

#[test]
fn nested_scoped_reduction_sum() {
    let ctx = MvarCtx::new();
    let lines = vec![
        "one two two".to_string(),
        "three three three".to_string(),
        "four".to_string(),
    ];
    // "two" (2) and "three" (3) appear more than once -> 2 repeated words.
    assert_eq!(count_repeated_words(&ctx, lines).unwrap(), 2);
}

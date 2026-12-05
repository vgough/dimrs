//! Inspect the Direct execution plan before any source is opened.
//!
//! Port of Ironbeam's `examples/explain_pipeline.rs` using lazy
//! `#[mvar_entry]` pipelines returning [`Recipe`].
//!
//! ```bash
//! cargo run -p mvar --example explain_pipeline
//! ```

use mvar::{from_seq, mvar_entry, select, JobConfig, MvarCtx, Recipe};

#[mvar_entry]
fn elementwise(ctx: &MvarCtx, numbers: Vec<i32>) -> Recipe<Vec<i32>> {
    let value = from_seq(ctx, numbers);
    let value = value * 2;
    #[scoped(numbers)]
    let mut result: Vec<i32>;
    if value % 3 == 0 {
        result.push(value);
    }
    result
}

#[mvar_entry]
fn fruit_counts(ctx: &MvarCtx, fruit: Vec<String>) -> Recipe<Vec<(String, i32)>> {
    let name = from_seq(ctx, fruit);
    #[scoped(name)]
    let mut count: i32;
    count += 1;

    #[scoped(fruit)]
    let mut result: Vec<(String, i32)>;
    result.push((name, count));
    result
}

#[mvar_entry]
fn fused_pipeline(ctx: &MvarCtx, numbers: Vec<i32>) -> Recipe<Vec<(i32, i32)>> {
    let value = from_seq(ctx, numbers);
    let value = value * 2;
    select(value > 100);
    let value = value + 10;
    select(value % 5 == 0);

    #[scoped(numbers)]
    let mut result: Vec<(i32, i32)>;
    result.push((value / 100, value));
    result
}

fn main() -> anyhow::Result<()> {
    let ctx = MvarCtx::new();

    println!("=== Elementwise pipeline ===");
    let elem = elementwise(&ctx, (1..=100_i32).collect());
    let plan = elem.plan()?;
    assert!(!plan.materialized);
    assert!(!elem.is_evaluated());
    println!("{}\n", plan.explain());

    println!("=== Grouping pipeline ===");
    let grouping = fruit_counts(
        &ctx,
        vec![
            "apple".to_owned(),
            "banana".to_owned(),
            "apple".to_owned(),
            "banana".to_owned(),
            "cherry".to_owned(),
        ],
    );
    let plan = grouping.plan()?;
    assert!(plan.materialized);
    assert!(!grouping.is_evaluated());
    println!("{}\n", plan.explain());

    println!("=== Fused pipeline with a smaller batch budget ===");
    let fused = fused_pipeline(&ctx, (1..=10_000_i32).collect());
    let config = JobConfig {
        buffer_budget_elements: 1_024,
        ..JobConfig::default()
    };
    let plan = fused.plan_with(&config)?;
    assert!(!plan.materialized);
    assert_eq!(plan.batch_limit, 1_024);
    assert!(!fused.is_evaluated());
    println!("{}", plan.explain());

    Ok(())
}

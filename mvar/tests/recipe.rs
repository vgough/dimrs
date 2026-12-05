use std::sync::atomic::{AtomicUsize, Ordering};

use mvar::{from_seq, mvar_entry, range, select, ExecutionMode, MvarCtx, Recipe};

static FOREACH_RUNS: AtomicUsize = AtomicUsize::new(0);
static INSPECT_RUNS: AtomicUsize = AtomicUsize::new(0);
static CACHE_RUNS: AtomicUsize = AtomicUsize::new(0);
static ERROR_RUNS: AtomicUsize = AtomicUsize::new(0);
static IMPLICIT_UNIT_RUNS: AtomicUsize = AtomicUsize::new(0);

fn record_foreach(val: i64) {
    let _ = val;
    FOREACH_RUNS.fetch_add(1, Ordering::SeqCst);
}

fn record_inspect(val: i64) {
    let _ = val;
    INSPECT_RUNS.fetch_add(1, Ordering::SeqCst);
}

fn record_cache(val: i64) {
    let _ = val;
    CACHE_RUNS.fetch_add(1, Ordering::SeqCst);
}

fn record_implicit_unit(val: i64) {
    let _ = val;
    IMPLICIT_UNIT_RUNS.fetch_add(1, Ordering::SeqCst);
}

fn maybe_fail(val: i64) -> i64 {
    ERROR_RUNS.fetch_add(1, Ordering::SeqCst);
    if val == 2 {
        panic!("boom at {val}");
    }
    val * 10
}

#[mvar_entry]
fn lazy_foreach(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<()> {
    let i = range(ctx, min, max);
    record_foreach(i);
}

#[mvar_entry]
fn lazy_inspect_sum(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<i64> {
    let i = range(ctx, min, max);
    record_inspect(i);
    #[scoped(min, max)]
    let mut total: i64;
    total += i;
    total
}

#[mvar_entry]
fn cached_sum(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<i64> {
    let i = range(ctx, min, max);
    record_cache(i);
    #[scoped(min, max)]
    let mut total: i64;
    total += i;
    total
}

#[mvar_entry]
fn streaming_collect(ctx: &MvarCtx, values: Vec<i32>) -> Recipe<Vec<i32>> {
    let v = from_seq(ctx, values);
    let doubled = v * 2;
    #[scoped(values)]
    let mut out: Vec<i32>;
    out.push(doubled);
    out
}

#[mvar_entry]
fn materialized_join(
    ctx: &MvarCtx,
    users: Vec<(i32, String)>,
    orders: Vec<(i32, i64)>,
) -> Recipe<i64> {
    let u = from_seq(ctx, users);
    let o = from_seq(ctx, orders);
    select(u.0 == o.0);
    #[scoped(users, orders)]
    let mut total: i64;
    total += o.1;
    total
}

#[mvar_entry]
fn failing_pipeline(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<Vec<i64>> {
    let i = range(ctx, min, max);
    let mapped = maybe_fail(i);
    #[scoped(min, max)]
    let mut out: Vec<i64>;
    out.push(mapped);
    out
}

#[derive(Debug, PartialEq, Eq)]
struct CustomErr(String);

impl From<anyhow::Error> for CustomErr {
    fn from(err: anyhow::Error) -> Self {
        Self(err.to_string())
    }
}

#[mvar_entry]
fn custom_error_sum(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<i64, CustomErr> {
    let i = range(ctx, min, max);
    #[scoped(min, max)]
    let mut total: i64;
    total += i;
    total
}

#[mvar_entry]
fn implicit_unit_entry(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<()> {
    let i = range(ctx, min, max);
    record_implicit_unit(i);
}

#[test]
fn entry_is_lazy_across_introspection_and_debug() {
    FOREACH_RUNS.store(0, Ordering::SeqCst);
    INSPECT_RUNS.store(0, Ordering::SeqCst);

    let ctx = MvarCtx::new();
    let p_foreach = lazy_foreach(&ctx, 1, 5);
    assert!(!p_foreach.is_evaluated());
    assert_eq!(FOREACH_RUNS.load(Ordering::SeqCst), 0);

    let _ = p_foreach.explain().unwrap();
    let _ = p_foreach.plan().unwrap();
    let _ = p_foreach.graph().unwrap();
    p_foreach.validate().unwrap();
    let dbg = format!("{p_foreach:?}");
    assert!(dbg.contains("evaluated: false"));
    assert!(!p_foreach.is_evaluated());
    assert_eq!(FOREACH_RUNS.load(Ordering::SeqCst), 0);

    p_foreach.run().unwrap();
    assert_eq!(FOREACH_RUNS.load(Ordering::SeqCst), 4);

    let p_sum = lazy_inspect_sum(&ctx, 1, 4);
    assert!(!p_sum.is_evaluated());
    assert_eq!(INSPECT_RUNS.load(Ordering::SeqCst), 0);
    let _ = p_sum.explain().unwrap();
    let _ = format!("{p_sum:?}");
    assert!(!p_sum.is_evaluated());
    assert_eq!(INSPECT_RUNS.load(Ordering::SeqCst), 0);

    assert_eq!(p_sum.run().unwrap(), 6);
    assert_eq!(INSPECT_RUNS.load(Ordering::SeqCst), 3);
}

#[test]
fn result_is_cached_across_accesses() {
    CACHE_RUNS.store(0, Ordering::SeqCst);
    let ctx = MvarCtx::new();
    let mut p = cached_sum(&ctx, 1, 5); // 1+2+3+4 = 10

    assert!(!p.is_evaluated());
    assert_eq!(CACHE_RUNS.load(Ordering::SeqCst), 0);

    assert!(p.is_ok());
    assert!(p.is_evaluated());
    assert_eq!(CACHE_RUNS.load(Ordering::SeqCst), 4);

    assert!(!p.is_err());
    assert_eq!(p.as_ref().unwrap(), &10);
    *p.as_mut().unwrap() += 5;
    assert_eq!(CACHE_RUNS.load(Ordering::SeqCst), 4);

    let explained = p.explain().unwrap();
    assert!(explained.contains("Direct plan:"));
    assert_eq!(CACHE_RUNS.load(Ordering::SeqCst), 4);

    let dbg = format!("{p:?}");
    assert!(dbg.contains("evaluated: true"));

    assert_eq!(p.unwrap(), 15);
    assert_eq!(CACHE_RUNS.load(Ordering::SeqCst), 4);
}

#[test]
fn introspection_streaming_and_materialized() {
    let ctx = MvarCtx::new();

    let streaming = streaming_collect(&ctx, vec![1, 2, 3]);
    let s_explain = streaming.explain().unwrap();
    let s_plan = streaming.plan().unwrap();
    assert_eq!(s_explain, s_plan.explain());
    assert!(s_explain.contains("Direct plan:"));
    assert!(s_explain.contains("streaming"));

    let custom_cfg = mvar::JobConfig {
        buffer_budget_elements: 1_024,
        ..mvar::JobConfig::default()
    };
    let custom_plan = streaming.plan_with(&custom_cfg).unwrap();
    assert_eq!(custom_plan.batch_limit, 1_024);
    assert_eq!(
        streaming.explain_with(&custom_cfg).unwrap(),
        custom_plan.explain()
    );
    assert!(!streaming.is_evaluated());
    let s_graph = streaming.graph().unwrap();
    assert!(!s_graph.nodes.is_empty());
    assert!(s_graph.fingerprint().unwrap().starts_with("sha256-v1:"));
    streaming.validate().unwrap();
    assert!(streaming.pipeline().is_some());
    assert!(streaming.output_key().is_some());
    assert_eq!(streaming.execution_mode(), Some(ExecutionMode::Sequential));
    assert_eq!(streaming.run().unwrap(), vec![2, 4, 6]);

    let materialized = materialized_join(
        &ctx,
        vec![(1, "a".to_string()), (2, "b".to_string())],
        vec![(1, 10), (1, 20)],
    );
    let m_explain = materialized.explain().unwrap();
    let m_plan = materialized.plan().unwrap();
    assert_eq!(m_explain, m_plan.explain());
    assert!(m_explain.contains("Direct plan:"));
    assert!(m_explain.contains("materialized"));
    materialized.validate().unwrap();
    assert_eq!(materialized.run().unwrap(), 30);
}

#[test]
fn multiple_lazy_recipes_from_same_ctx_are_isolated() {
    let ctx = MvarCtx::new();
    let p1 = streaming_collect(&ctx, vec![1, 2]);
    let p2 = streaming_collect(&ctx, vec![10, 20, 30]);

    assert!(!p1.is_evaluated());
    assert!(!p2.is_evaluated());

    let e1 = p1.explain().unwrap();
    let e2 = p2.explain().unwrap();
    assert!(e1.contains("Direct plan:"));
    assert!(e2.contains("Direct plan:"));

    assert_eq!(p2.run().unwrap(), vec![20, 40, 60]);
    assert_eq!(p1.run().unwrap(), vec![2, 4]);
}

#[test]
fn result_like_api_methods_work() -> anyhow::Result<()> {
    let ctx = MvarCtx::new();

    assert_eq!(streaming_collect(&ctx, vec![2]).run()?, vec![4]);
    assert_eq!(streaming_collect(&ctx, vec![3]).into_result()?, vec![6]);

    let from_std: anyhow::Result<Vec<i32>> = streaming_collect(&ctx, vec![4]).into();
    assert_eq!(from_std?, vec![8]);

    let back_to_recipe: Recipe<i32, &str> = Ok(42).into();
    assert_eq!(back_to_recipe.run().unwrap(), 42);

    assert!(Recipe::<i32, &str>::from_ok(7).is_ok_and(|v| *v == 7));
    assert!(Recipe::<i32, &str>::from_err("bad").is_err_and(|e| *e == "bad"));
    assert_eq!(Recipe::<i32, &str>::from_ok(7).ok(), Some(7));
    assert_eq!(Recipe::<i32, &str>::from_err("bad").err(), Some("bad"));

    assert_eq!(Recipe::<i32, &str>::from_ok(9).expect("should be ok"), 9);
    assert_eq!(Recipe::<i32, &str>::from_err("oops").unwrap_err(), "oops");
    assert_eq!(
        Recipe::<i32, &str>::from_err("oops").expect_err("should be err"),
        "oops"
    );
    assert_eq!(Recipe::<i32, &str>::from_err("oops").unwrap_or(11), 11);
    assert_eq!(
        Recipe::<i32, &str>::from_err("oops").unwrap_or_else(|e| e.len() as i32),
        4
    );
    assert_eq!(Recipe::<i32, &str>::from_err("oops").unwrap_or_default(), 0);

    let mut seen_ok = 0;
    let p_ok = Recipe::<i32, &str>::from_ok(5).inspect(|v| seen_ok = *v);
    assert_eq!(seen_ok, 5);
    assert!(p_ok.is_evaluated());
    assert_eq!(p_ok.unwrap(), 5);

    let mut seen_err = "";
    let p_err = Recipe::<i32, &str>::from_err("fail").inspect_err(|e| seen_err = e);
    assert_eq!(seen_err, "fail");
    assert!(p_err.is_evaluated());
    assert_eq!(p_err.unwrap_err(), "fail");

    assert_eq!(Recipe::<i32, &str>::from_ok(3).map(|v| v * 2), Ok(6));
    assert_eq!(
        Recipe::<i32, &str>::from_err("e").map_err(|e| e.len()),
        Err(1)
    );
    assert_eq!(Recipe::<i32, &str>::from_err("e").map_or(99, |v| v), 99);
    assert_eq!(
        Recipe::<i32, &str>::from_err("abc").map_or_else(|e| e.len() as i32, |v| v),
        3
    );
    assert_eq!(
        Recipe::<i32, &str>::from_ok(3).and_then(|v| Ok(v + 1)),
        Ok(4)
    );
    assert_eq!(
        Recipe::<i32, &str>::from_err("e").or_else(|_| Ok::<i32, usize>(12)),
        Ok(12)
    );

    let empty = Recipe::<i32>::from_ok(1);
    assert!(empty.pipeline().is_none());
    assert!(empty.output_key().is_none());
    assert!(empty.execution_mode().is_none());
    assert!(empty.explain().is_err());
    assert!(empty.plan().is_err());
    assert!(empty.graph().is_err());
    assert!(empty.validate().is_err());

    Ok(())
}

#[test]
fn runtime_error_is_lazy_and_cached() {
    ERROR_RUNS.store(0, Ordering::SeqCst);
    let ctx = MvarCtx::new();
    let p = failing_pipeline(&ctx, 1, 4);

    assert!(!p.is_evaluated());
    assert_eq!(ERROR_RUNS.load(Ordering::SeqCst), 0);
    assert!(p.explain().is_ok());
    assert!(!p.is_evaluated());
    assert_eq!(ERROR_RUNS.load(Ordering::SeqCst), 0);

    assert!(p.is_err());
    assert!(p.is_evaluated());
    let runs_after_first = ERROR_RUNS.load(Ordering::SeqCst);
    assert!(runs_after_first >= 1);

    assert!(p.as_ref().is_err());
    assert_eq!(ERROR_RUNS.load(Ordering::SeqCst), runs_after_first);

    let err = p.unwrap_err();
    assert!(!err.to_string().is_empty());
    assert_eq!(ERROR_RUNS.load(Ordering::SeqCst), runs_after_first);
}

#[test]
fn custom_error_type_works() {
    let ctx = MvarCtx::new();
    let p: Recipe<i64, CustomErr> = custom_error_sum(&ctx, 1, 5);
    assert!(!p.is_evaluated());
    assert_eq!(p.run(), Ok(10));
}

#[test]
fn implicit_unit_return_works() {
    IMPLICIT_UNIT_RUNS.store(0, Ordering::SeqCst);
    let ctx = MvarCtx::new();
    let p = implicit_unit_entry(&ctx, 0, 3);
    assert!(!p.is_evaluated());
    assert_eq!(IMPLICIT_UNIT_RUNS.load(Ordering::SeqCst), 0);
    p.run().unwrap();
    assert_eq!(IMPLICIT_UNIT_RUNS.load(Ordering::SeqCst), 3);
}

#[test]
fn parallel_execution_mode_works_with_recipe() {
    let ctx = MvarCtx::with_mode(ExecutionMode::Parallel);
    let p = streaming_collect(&ctx, vec![1, 2, 3, 4]);
    assert_eq!(p.execution_mode(), Some(ExecutionMode::Parallel));
    assert!(!p.is_evaluated());
    assert!(p.explain().unwrap().contains("Direct plan:"));
    assert!(!p.is_evaluated());
    assert_eq!(p.run().unwrap(), vec![2, 4, 6, 8]);
}

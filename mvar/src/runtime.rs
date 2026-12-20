//! Runtime helpers called by macro-expanded `mvar` code.

use std::hash::Hash;
use std::ops::{Add, AddAssign};

use ironbeam::v5::prelude::{ElementwiseExt, KeyedExt};

use crate::{Element, MvarCtx, PCollection, Recipe};

/// Enters `fn_name`, runs `build` to assemble the terminal `PCollection<U>` and
/// any eagerly-captured state `S`, and wraps the result in a lazy `Recipe<T, E>`.
pub fn build_recipe<U, S, T, E>(
    ctx: &MvarCtx,
    fn_name: &'static str,
    build: impl FnOnce() -> anyhow::Result<(PCollection<U>, S)>,
    extract: impl FnOnce(S, Vec<U>) -> anyhow::Result<T> + 'static,
) -> Recipe<T, E>
where
    U: Element,
    S: 'static,
    T: 'static,
    E: From<anyhow::Error> + 'static,
{
    MvarCtx::enter_function(ctx, fn_name);
    match build().and_then(|(term, state)| Ok((term.output(&ctx.next_key("output"))?, state))) {
        Ok((output, state)) => Recipe::from_output(
            ctx.pipeline(),
            output,
            ctx.execution_mode(),
            move |collected| collected.and_then(|v| extract(state, v)).map_err(Into::into),
        ),
        Err(err) => {
            let msg = err.to_string();
            Recipe::from_build_error(err.into(), msg)
        }
    }
}

/// Enters `fn_name`, builds and collects the pipeline synchronously, and runs `extract`.
pub fn run_eager<U, S, T>(
    ctx: &MvarCtx,
    fn_name: &'static str,
    build: impl FnOnce() -> anyhow::Result<(PCollection<U>, S)>,
    extract: impl FnOnce(S, Vec<U>) -> anyhow::Result<T>,
) -> T
where
    U: Element,
{
    MvarCtx::enter_function(ctx, fn_name);
    let (term, state) = build().expect("mvar pipeline build failed");
    let collected = ctx.collect(term).expect("mvar pipeline failed");
    extract(state, collected).expect("mvar pipeline failed")
}

/// Extracts the single element produced by a global reduction.
pub fn into_single<T>(vec: Vec<T>) -> anyhow::Result<T> {
    vec.into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("mvar pipeline produced no elements"))
}

/// Adds `delta` into `acc` while unifying both operands to the same type `T`.
#[inline]
pub fn add_assign_same<T: AddAssign<T>>(mut acc: T, delta: T) -> T {
    acc += delta;
    acc
}

/// Extends an accumulator collection `acc` with `items` and returns it.
#[inline]
pub fn extend_collection<C: Extend<T>, T>(mut acc: C, items: Vec<T>) -> C {
    acc.extend(items);
    acc
}

/// Collects a generator `PCollection<T>` and returns its first element.
pub fn collect_first<T: Element>(ctx: &MvarCtx, coll: PCollection<T>) -> T {
    ctx.collect(coll)
        .expect("mvar generator failed")
        .into_iter()
        .next()
        .expect("mvar generator produced no elements")
}

/// Applies an elementwise map stage to `dim`.
pub fn map<T: Element, U: Element>(
    ctx: &MvarCtx,
    dim: PCollection<T>,
    f: impl Fn(T) -> U + Send + Sync + 'static,
) -> anyhow::Result<PCollection<U>> {
    Ok(dim.map_named(&ctx.next_key("map"), f)?)
}

/// Applies a side-effecting inspect stage to `dim`.
pub fn inspect<T: Element>(
    ctx: &MvarCtx,
    dim: PCollection<T>,
    f: impl Fn(T) -> T + Send + Sync + 'static,
) -> anyhow::Result<PCollection<T>> {
    Ok(dim.map_named(&ctx.next_key("inspect"), f)?)
}

/// Applies a filter predicate to `dim`.
pub fn filter<T: Element + Clone>(
    ctx: &MvarCtx,
    dim: PCollection<T>,
    pred: impl Fn(T) -> bool + Send + Sync + 'static,
) -> anyhow::Result<PCollection<T>> {
    Ok(dim.filter_named(&ctx.next_key("filter"), move |v| pred(v.clone()))?)
}

/// Flat-maps each element of `dim` using a sub-generator `f`.
pub fn flat_map_gen<T: Element, U: Element>(
    ctx: &MvarCtx,
    dim: PCollection<T>,
    f: impl Fn(&MvarCtx, T) -> PCollection<U> + Send + Sync + 'static,
) -> anyhow::Result<PCollection<U>> {
    Ok(dim.flat_map_named(&ctx.next_key("flat_map"), move |val| {
        let sub_ctx = MvarCtx::new();
        let sub_coll = f(&sub_ctx, val);
        sub_ctx.collect(sub_coll).expect("mvar generator failed")
    })?)
}

/// Inner-joins `left` and `right` by keys extracted via `left_kv` and `right_kv`.
pub fn join_inner<K, L, R>(
    ctx: &MvarCtx,
    left: PCollection<L>,
    left_kv: impl Fn(L) -> (K, L) + Send + Sync + 'static,
    right: PCollection<R>,
    right_kv: impl Fn(R) -> (K, R) + Send + Sync + 'static,
) -> anyhow::Result<PCollection<(L, R)>>
where
    K: Element + Eq + Hash + Clone,
    L: Element + Clone,
    R: Element + Clone,
{
    let jl = left.map_named(&ctx.next_key("key_by"), left_kv)?;
    let jr = right.map_named(&ctx.next_key("key_by"), right_kv)?;
    Ok(jl
        .join_inner_named(&ctx.next_key("join_inner"), &jr)?
        .map_named(&ctx.next_key("join_flatten"), |(_, (l, r))| (l, r))?)
}

/// Left-joins `left` and `right` by keys, filling unmatched right values with `R::default()`.
pub fn join_left<K, L, R>(
    ctx: &MvarCtx,
    left: PCollection<L>,
    left_kv: impl Fn(L) -> (K, L) + Send + Sync + 'static,
    right: PCollection<R>,
    right_kv: impl Fn(R) -> (K, R) + Send + Sync + 'static,
) -> anyhow::Result<PCollection<(L, R)>>
where
    K: Element + Eq + Hash + Clone,
    L: Element + Clone,
    R: Element + Clone + Default,
{
    let jl = left.map_named(&ctx.next_key("key_by"), left_kv)?;
    let jr = right.map_named(&ctx.next_key("key_by"), right_kv)?;
    Ok(jl
        .join_left_named(&ctx.next_key("join_left"), &jr)?
        .map_named(&ctx.next_key("join_flatten"), |(_, (l, r))| {
            (l, r.unwrap_or_default())
        })?)
}

/// Right-joins `left` and `right` by keys, filling unmatched left values with `L::default()`.
pub fn join_right<K, L, R>(
    ctx: &MvarCtx,
    left: PCollection<L>,
    left_kv: impl Fn(L) -> (K, L) + Send + Sync + 'static,
    right: PCollection<R>,
    right_kv: impl Fn(R) -> (K, R) + Send + Sync + 'static,
) -> anyhow::Result<PCollection<(L, R)>>
where
    K: Element + Eq + Hash + Clone,
    L: Element + Clone + Default,
    R: Element + Clone,
{
    let jl = left.map_named(&ctx.next_key("key_by"), left_kv)?;
    let jr = right.map_named(&ctx.next_key("key_by"), right_kv)?;
    Ok(jl
        .join_right_named(&ctx.next_key("join_right"), &jr)?
        .map_named(&ctx.next_key("join_flatten"), |(_, (l, r))| {
            (l.unwrap_or_default(), r)
        })?)
}

/// Full-outer-joins `left` and `right` by keys, filling unmatched values with `Default::default()`.
pub fn join_full<K, L, R>(
    ctx: &MvarCtx,
    left: PCollection<L>,
    left_kv: impl Fn(L) -> (K, L) + Send + Sync + 'static,
    right: PCollection<R>,
    right_kv: impl Fn(R) -> (K, R) + Send + Sync + 'static,
) -> anyhow::Result<PCollection<(L, R)>>
where
    K: Element + Eq + Hash + Clone,
    L: Element + Clone + Default,
    R: Element + Clone + Default,
{
    let jl = left.map_named(&ctx.next_key("key_by"), left_kv)?;
    let jr = right.map_named(&ctx.next_key("key_by"), right_kv)?;
    Ok(jl
        .join_full_named(&ctx.next_key("join_full"), &jr)?
        .map_named(&ctx.next_key("join_flatten"), |(_, (l, r))| {
            (l.unwrap_or_default(), r.unwrap_or_default())
        })?)
}

/// Compile-time helper used in retained type-check bodies to verify `Default`
/// bounds for `#[or_default(...)]` variables at the `select(...)` site.
#[inline]
pub fn assert_default<T: Default>(_: &T) {}

/// Sums all elements in `dim` globally.
pub fn sum_globally<T>(ctx: &MvarCtx, dim: PCollection<T>) -> anyhow::Result<PCollection<T>>
where
    T: Element + Add<Output = T> + Default,
{
    Ok(dim.sum_globally_named(&ctx.next_key("sum_globally"))?)
}

/// Maps each element to `(key, delta)` via `to_kv` and sums values per key.
pub fn sum_per_key<In, K, V>(
    ctx: &MvarCtx,
    dim: PCollection<In>,
    to_kv: impl Fn(In) -> (K, V) + Send + Sync + 'static,
) -> anyhow::Result<PCollection<(K, V)>>
where
    In: Element,
    K: Element + Eq + Hash + Clone,
    V: Element + Add<Output = V> + Default,
{
    let keyed = dim.map_named(&ctx.next_key("map"), to_kv)?;
    Ok(keyed.sum_per_key_named(&ctx.next_key("sum_per_key"))?)
}

/// Maps each element to `(key, delta)` via `to_kv`, sums per key, and applies
/// an initial value `init()` once per key.
pub fn sum_per_key_with_init<In, K, V>(
    ctx: &MvarCtx,
    dim: PCollection<In>,
    to_kv: impl Fn(In) -> (K, V) + Send + Sync + 'static,
    init: impl Fn() -> V + Send + Sync + 'static,
) -> anyhow::Result<PCollection<(K, V)>>
where
    In: Element,
    K: Element + Eq + Hash + Clone,
    V: Element + Add<Output = V> + AddAssign<V> + Default,
{
    let summed = sum_per_key(ctx, dim, to_kv)?;
    Ok(summed.map_named(&ctx.next_key("map"), move |(k, sum)| {
        (k, add_assign_same(init(), sum))
    })?)
}

/// Combines all elements in `dim` globally using closure-driven `Fold` hooks.
pub fn fold_globally<V, A>(
    ctx: &MvarCtx,
    dim: PCollection<V>,
    init: impl Fn() -> A + Send + Sync + 'static,
    step: impl Fn(A, V) -> A + Send + Sync + 'static,
    merge: impl Fn(A, A) -> A + Send + Sync + 'static,
) -> anyhow::Result<PCollection<A>>
where
    V: Element,
    A: Element + Clone,
{
    Ok(dim.combine_globally_lifted_named(
        &ctx.next_key("combine_globally"),
        Fold { init, step, merge },
    )?)
}

/// Runs side-effect `f` on every element of `dim`, producing a dummy `u8` collection.
pub fn foreach<T: Element>(
    ctx: &MvarCtx,
    dim: PCollection<T>,
    f: impl Fn(T) + Send + Sync + 'static,
) -> anyhow::Result<PCollection<u8>> {
    Ok(dim.map_named(&ctx.next_key("map"), move |v| {
        f(v);
        0u8
    })?)
}

/// Generic closure-driven combiner used by macro-expanded conditional reductions.
struct Fold<Init, Step, Merge> {
    init: Init,
    step: Step,
    merge: Merge,
}

impl<V, A, Init, Step, Merge> ironbeam::CombineFn<V, A, A> for Fold<Init, Step, Merge>
where
    V: Element,
    A: Element + Clone,
    Init: Fn() -> A + Send + Sync + 'static,
    Step: Fn(A, V) -> A + Send + Sync + 'static,
    Merge: Fn(A, A) -> A + Send + Sync + 'static,
{
    fn create(&self) -> A {
        (self.init)()
    }

    fn add_input(&self, acc: &mut A, v: V) {
        *acc = (self.step)(acc.clone(), v);
    }

    fn merge(&self, acc: &mut A, other: A) {
        *acc = (self.merge)(acc.clone(), other);
    }

    fn finish(&self, acc: A) -> A {
        acc
    }
}

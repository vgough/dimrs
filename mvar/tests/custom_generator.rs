//! Proves that generators can be defined by *any* crate — not just `mvar`
//! itself — with no changes to the `mvar` crate. `evens` below is a
//! completely ordinary use of the public `#[mvar_generator]` mechanism.

use mvar::{mvar_entry, mvar_generator, registry, source, MvarCtx, PCollection, Recipe};

/// A user-defined generator yielding every even integer in `[min, max)`.
#[mvar_generator]
fn evens(ctx: &MvarCtx, min: i64, max: i64) -> PCollection<i64> {
    source(ctx, (min..max).filter(|n| n % 2 == 0).collect::<Vec<_>>())
}

#[mvar_entry]
fn sum_evens(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<i64> {
    let i = evens(ctx, min, max);
    #[scoped(min, max)]
    let mut total: i64;
    total += i;
    total
}

#[test]
fn custom_generator_drives_an_mvar_pipeline() {
    let ctx = MvarCtx::new();
    // 0 + 2 + 4 + 6 + 8 = 20
    assert_eq!(sum_evens(&ctx, 0, 10).unwrap(), 20);
}

#[mvar_entry]
fn sum_large_evens(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<i64> {
    let i = evens(ctx, min, max);
    #[scoped(min, max)]
    let mut total: i64;
    if i > 4 {
        total += i;
    }
    total
}

#[test]
fn custom_generator_supports_a_filter_guard() {
    let ctx = MvarCtx::new();
    // 6 + 8 = 14
    assert_eq!(sum_large_evens(&ctx, 0, 10).unwrap(), 14);
}

#[test]
fn custom_generator_works_outside_a_pipeline() {
    let ctx = MvarCtx::new();
    // Direct (non-#[mvar]) calls fall back to the first produced element.
    assert_eq!(evens(&ctx, 1, 10), 2);
}

#[test]
fn custom_generator_is_registered() {
    let name = concat!(module_path!(), "::evens");
    let ctx = MvarCtx::new();
    let _ = evens(&ctx, 0, 1);
    assert!(registry::get_producer(name).is_some());
    assert!(registry::list_producers().contains(&name));
}

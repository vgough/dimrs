# Pipeline reference

The [README](../README.md) walks through the six example programs. This
reference covers the rules for writing new pipelines and how the macros
translate them to [Ironbeam v5.0.0](../mvar/Cargo.toml).

## Choose an entry point

Use `#[mvar_entry]` for a lazy pipeline. The first parameter is a named
`&MvarCtx`. Other inputs and the final result are ordinary Rust values.
Keep `PCollection<T>` inside generators. Write the body as if it returned
`T` and declare the return type as `Recipe<T>`.

The default error type is `anyhow::Error`. For `Recipe<T, E>`, use
`E: From<anyhow::Error> + 'static`. The runtime stores graph construction
errors returned by the builder in an already evaluated recipe. For a
successfully built graph, `.run()` executes the terminal output with
`DirectRunner::run_collect` and returns `Result<T, E>`.

### Eager execution with `#[mvar]`

If the caller needs a plain value immediately, declare the result as `T`
and call the generated function through `bind!`.

```rust
use mvar::{bind, mvar, range, MvarCtx};

#[mvar]
fn sum(ctx: &MvarCtx, min: i64, max: i64) -> i64 {
    let i = range(ctx, min, max);
    #[reduce]
    let mut total: i64;
    total += i;
    total
}

fn main() {
    let run_sum = bind!(sum);
    assert_eq!(run_sum(&MvarCtx::new(), 1, 11), 55);
}
```

A direct call to this `sum` invokes the scalar body retained for type checking.
`bind!(sum)` selects the pipeline wrapper, which uses `MvarCtx::collect` and
panics on build or execution errors. For `#[mvar_entry]`, both call forms
return the same kind of lazy recipe.

## Define a generator

A generator takes `&MvarCtx` first and returns a `PCollection<T>`. Any crate
can define one using the public API.

```rust
use mvar::{mvar_generator, source, MvarCtx, PCollection};

#[mvar_generator]
fn evens(ctx: &MvarCtx, min: i64, max: i64) -> PCollection<i64> {
    source(ctx, (min..max).filter(|n| n % 2 == 0))
}
```

Use `let i = evens(ctx, min, max);` in place of `range` in the sum example.
The result for bounds 1 and 11 is 30. See the
[custom generator tests](../mvar/tests/custom_generator.rs) for complete uses.

### Choose when to read the input

- `source(ctx, iter)` consumes the iterator when the source is built.
  Root generators such as `range` and `from_seq` can therefore load data
  into memory before you run the recipe.
- `streaming_source(ctx, config_digest, open)` takes a function that opens
  a fallible iterator during execution. The digest identifies the source
  configuration. See [`read_lines`](../mvar/src/stdlib.rs) for a file-backed
  example.

### Call a generator outside a pipeline

`#[mvar_generator]` creates two items with the original visibility.
`evens::produce(ctx, min, max)` builds the collection. A direct call to
`evens(ctx, min, max)` collects it and returns the first element, panicking
on an empty collection or execution error.

The first call to `produce` registers the generator's fully qualified name
with [`mvar::registry`](../mvar/src/registry.rs). This can happen while
building a recipe. `list_producers()` shows names registered so far.

## What the macro recognizes

[Analysis](../mvar-macros/src/analyze/mod.rs) uses syntax and the name of
the context parameter. The examples call it `ctx`.

1. A `let` initialized by a function path called with `ctx` first is a
   generator call. If its remaining arguments reference no active stream,
   it starts an independent stream. If they reference one, it expands each
   element of that stream into zero or more elements.
2. Another `let` expression that uses one active stream maps each element to
   a new value. A map or expansion replaces that stream's bindings. Carry
   any values you still need in the new value, for example as a tuple.
   Compute unrelated scalar locals outside the annotated function.
3. Use `select` before declaring accumulators. A predicate on one stream
   filters it. Equality between two independent streams joins them and
   keeps both bindings. A join key must come from one side. Join streams
   before using them together in a map, expansion, side effect or reduction.
4. Optionally declare one `#[group_by(key)]` accumulator on an active binding.
   Accumulate with `+=`, then use the key and its accumulated value in a
   global reduction.
5. Finish with a global `#[reduce]` sum, collection or conditional reduction,
   or use a final side effect on an ungrouped stream. A guard around `+=` or
   `.push()` must reference the stream and have no `else` branch. Multiple
   global accumulators require a conditional assignment block.

Both entry styles retain a rewritten body for Rust type checking. The
[expansion code](../mvar-macros/src/expand/mod.rs) strips the pipeline
attributes, supplies missing initializers and checks grouping keys and
`Default` bounds for outer joins.

## How the graph is built

Analysis records the active bindings for each stream. The resulting
[`MvarProgram`](../mvar-macros/src/analyze/program.rs) contains stream
operations, an optional keyed reduction and a terminal operation.
[Synthesis](../mvar-macros/src/synthesize/ironbeam.rs) emits calls to the
[runtime helpers](../mvar/src/runtime.rs). Each pipeline wrapper resets
the context's graph and records the function name before calling producers.

| Pipeline operation | Ironbeam operation |
| --- | --- |
| In-memory or streaming source | `Pipeline::from_iter` or `Pipeline::bounded_source` |
| Map, pass-through inspection or terminal side effect | `map_named` |
| Single-stream predicate or reduction guard | `filter_named` |
| Dependent generator | `flat_map_named` with a subpipeline for each input |
| Equality join | `map_named` to extract keys, `join_{inner,left,right,full}_named`, then `map_named` to flatten |
| Keyed sum | `sum_per_key_named`, then an extra map for an explicit initializer |
| Global sum | `sum_globally_named` |
| Conditional reduction | `combine_globally_lifted_named` using the condition for both updates and merges |
| Collection | `map_named`, then extend the accumulator with the collected items |

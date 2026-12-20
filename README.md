# Dimensional Programming in Rust (`dimrs`)

`dimrs` is a Rust workspace (`mvar` and `mvar-macros`) implementing the `mvar` dimensional programming model entirely through procedural macros.

## Overview

The `mvar` model treats programs as operating over *dimensional variables* — values that simultaneously represent a stream of possibilities, executing downstream logic over every element or matched combination. In Go this requires an external code-generation tool (the `_mvar` suffix convention) because Go lacks compile-time metaprogramming. In Rust, the transformation is performed at compile time by proc macros built with `syn`, `quote`, and `proc-macro2`:

- `#[mvar_entry]`: Primary entry point for top-level pipelines. Takes `&MvarCtx` as its first parameter, accepts and returns non-dimensional values (no `PCollection<_>`), constructs an Ironbeam v5 pipeline lazily, and returns a `Recipe<T>` (or `Recipe<T, E>`).
- `#[mvar]`: Rewrites a function into an eager pipeline wrapper accessed via `bind!(fn_name)`, while retaining the rewritten sequential body for type-checking.
- `#[mvar_generator]`: Marks a function returning `PCollection<T>` as a dimensional constructor usable inside `#[mvar_entry]` / `#[mvar]` bodies.
- `#[scoped]` / `#[scoped(...)]`: Declares reduction accumulators inside a pipeline body — either keyed to an active dimensional variable (`#[scoped(word)]`) or scoped to the whole function (`#[scoped]` or `#[scoped(param1, param2)]`).

Because proc macros operate purely syntactically and **cannot infer types of local variables**, dimensional identification relies on call-site conventions rather than type resolution. A rewritten copy of the original sequential function body is retained (with `#[scoped]` attributes stripped, scope bases borrow-checked, and missing initializers filled in with `Default::default()`) so the Rust compiler performs full type checking after macro expansion.

***

## Quick Examples

### Lazy Sum and Plan Inspection

Calling an `#[mvar_entry]` function builds the Ironbeam pipeline graph without executing it, returning a `Recipe<T>`. You can inspect the plan before running it with `.run()` (or accessing the result via `.unwrap()`, `.as_ref()`, etc., which runs once and caches the result):

```rust
use mvar::{mvar_entry, range, MvarCtx, Recipe};

#[mvar_entry]
fn sum(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<i64> {
    let i = range(ctx, min, max);
    #[scoped]
    let mut total: i64;
    total += i;
    total
}

fn main() -> anyhow::Result<()> {
    let ctx = MvarCtx::new();
    let pending = sum(&ctx, 1, 11);
    println!("{}", pending.explain()?); // inspect without executing
    let total = pending.run()?;         // execute and get 55
    println!("sum = {total}");
    Ok(())
}
```

### Inner Join via `select`

Independent dimensions are combined via equality predicates in `select(...)`. Side-effects written before a reduction become pass-through `inspect` stages on the active stream:

```rust
use mvar::{from_seq, mvar_entry, select, MvarCtx, Recipe};

#[mvar_entry]
fn join(ctx: &MvarCtx, users: Vec<(String, String)>, orders: Vec<(String, u32)>) -> Recipe<u64> {
    let user = from_seq(ctx, users);
    let order = from_seq(ctx, orders);
    select(user.0 == order.0); // inner join of two independent dimensions
    println!("{user:?} {order:?}");

    #[scoped]
    let mut count: u64;
    count += 1;
    count
}
```

### Multi-Stage Dimensions and Scoped Reductions (Word Count)

Dependent generators expand each element into a new stream (lines → words), keyed `#[scoped(word)]` performs a partial reduction per word, and function-scoped `#[scoped]` reduces across the whole call:

```rust
use mvar::{from_seq, mvar_entry, read_lines, MvarCtx, Recipe};

#[mvar_entry]
fn top_word(ctx: &MvarCtx, filename: &str) -> Recipe<(String, i32)> {
    let line = read_lines(ctx, filename);
    let word = from_seq(ctx, line.split(' ').map(str::to_string));
    let word = to_lower(word);

    #[scoped(word)]
    let mut count: i32;
    if !word.is_empty() {
        count += 1;
    }

    #[scoped]
    let mut best: String;
    #[scoped]
    let mut best_count: i32;
    if count > best_count {
        best = word;
        best_count = count;
    }

    (best, best_count)
}

fn to_lower(word: String) -> String {
    word.to_lowercase()
}
```

### Custom Generators

Any crate can define generators using `#[mvar_generator]` with `source(...)` (in-memory iterator) or `streaming_source(...)` (lazily opened on execution, as used by `read_lines`):

```rust
use mvar::{mvar_generator, source, MvarCtx, PCollection};

#[mvar_generator]
fn evens(ctx: &MvarCtx, min: i64, max: i64) -> PCollection<i64> {
    source(ctx, (min..max).filter(|n| n % 2 == 0).collect::<Vec<_>>())
}
```

***

## The Core Execution Model

In `mvar`, each dimensional variable belongs to an active stream backed by an Ironbeam v5 `PCollection<T>`:

- **Root generators**: A generator call whose non-`ctx` arguments do not reference any active stream opens a new independent stream.
- **Dependent generators**: A generator call referencing a single active stream becomes a 1-to-many `flat_map` expansion over that stream (e.g., `line` → `word`).
- **Derived expressions**: A `let` binding whose initializer references a single active stream (and is not a generator call) becomes an elementwise `map` on that stream (e.g., `let value = value * 2;` or `let word = to_lower(word);`).
- **`select(...)` filtering and joins**:
  - A predicate referencing a single stream compiles to a `filter`.
  - An equality predicate (`lhs == rhs`) spanning two distinct streams compiles to an **inner join** (`join_inner_named`), merging their binding patterns so both variables stay in scope.
  - Annotating a `select(...)` statement with `#[or_default(var, ...)]` allows the listed variable(s) to take `Default::default()` when unmatched, compiling to **left**, **right**, or **full outer joins** (`join_left_named`, `join_right_named`, `join_full_named`), including N-way equality joins and composite tuple keys.
    - Annotated `select(...)` statements only allow equality join clauses (`lhs == rhs`); place pre- or post-join filters in separate `select(...)` statements so evaluation order is explicit.
    - Defaulted variables must implement `Default`, and all variables belonging to an already-joined stream must be listed together to default that side.
    - Because unmatched rows hold `Default::default()` rather than `None`, counts like `count += 1` still see unmatched rows and later joins keyed on a defaulted variable can match real default keys.
  - Conjunctions (`&&`) are split into clauses and processed iteratively, supporting N-way chained joins in a single `select(...)` or across multiple `select(...)` calls.
  - Unjoined independent dimensions do **not** form an implicit Cartesian product — analysis rejects reducing, deriving from, inspecting, or chaining across multiple unjoined streams until they are joined via `select(lhs == rhs)`.
- **Side-effects**: Statements referencing an active stream become pass-through `inspect` stages when followed by further pipeline stages or reductions, or terminal `foreach` stages when no reduction is declared.
- **Explicit reductions (`#[scoped]`)**: All reductions use `#[scoped]` / `#[scoped(...)]`:
  - **Keyed reduction**: `#[scoped(dim)]` groups and sums by a single active dimensional variable (`+=`, with an optional `if` guard).
  - **Function-scoped reduction**: Bare `#[scoped]` is shorthand for scoping to every non-`ctx` function parameter; you can also list them explicitly (`#[scoped(min, max)]`).
  - **Initializers**: Explicit initializers (e.g., `let mut total: i64 = 100;` or `let mut best: i32 = i32::MIN;`) are supported; omitting the initializer defaults to `Default::default()`.
  - **Supported reduction shapes**: Global sum (`+=`), collection (`Vec::push` / `.push(...)`), and conditional reduction (`if <cond> { target = value; ... }`), each with optional keyed pre-aggregation.

The workspace compiles against Ironbeam v5 (`v5.0.0`) via runtime helpers in `mvar/src/runtime.rs`:

| `mvar` construct | Ironbeam v5 operation |
| --- | --- |
| Root generator (`source` / `streaming_source`) | `Pipeline::from_iter` / `Pipeline::bounded_source` |
| Derived `let` binding | `map_named` |
| Side-effect before reduction (`inspect`) / terminal `foreach` | `map_named` |
| Single-stream `select(...)` / `if` guard | `filter_named` |
| Dependent generator (`ctx` first arg referencing stream) | `flat_map_named` |
| Equi-join `select(lhs == rhs)` (with optional `#[or_default(...)]`) | `map_named` (key) + `join_{inner,left,right,full}_named` + `map_named` (flatten) |
| Keyed `#[scoped(dim)]` | `sum_per_key_named` (plus `map_named` for explicit initializer) |
| Function-scoped `#[scoped]` sum | `sum_globally_named` |
| Function-scoped `#[scoped]` conditional fold | `combine_globally_lifted_named` |
| Function-scoped `#[scoped]` `.push(...)` collect | `map_named` + collect into accumulator |
| Plan / execute (`Recipe` & `DirectRunner`) | `DirectRunner::{explain, validate, run_collect}` |

***

## Analysis Pass: Identifying Dimensional Variables

The analysis pass (`mvar-macros/src/analyze`) is purely syntactic and reads the annotated function's parameter names (recording the first `&MvarCtx` parameter name, e.g. `ctx`):

1. **Generator call**: Any `let` binding whose RHS is a plain-path function call with `ctx` as its first argument is treated as a dimensional constructor — regardless of which crate defines it.
2. **Derived binding**: A `let` binding whose RHS references a single active stream (without `ctx` as first arg) is treated as a `Map` on that stream. Plain non-dimensional `let` bindings that do not reference an active stream or carry `#[scoped]` are currently rejected.
3. **Scoped reduction**: A `let` binding annotated with `#[scoped]` or `#[scoped(...)]` is classified as a keyed reduction (if its basis is an active dimensional variable) or an outer function-scoped reduction (if bare or referencing function parameters).

```rust
let line = read_lines(ctx, filename);                        // root generator (new stream)
let word = from_seq(ctx, line.split(' ').map(str::to_string)); // dependent generator (flat_map)
let word = to_lower(word);                                   // derived binding (map)

#[scoped(word)]
let mut count: i32;                                          // keyed reduction (sum_per_key)
```

For third-party generators, `#[mvar_generator]` splits a function `fn foo(ctx: &MvarCtx, ...) -> PCollection<T>` into two public items sharing the name `foo`:

- A scalar surface function `fn foo(ctx: &MvarCtx, ...) -> T` (value namespace) used to type-check call sites.
- An empty `enum foo` (type namespace) with an associated `foo::produce(ctx: &MvarCtx, ...) -> PCollection<T>` function that synthesis invokes, which automatically registers the generator in `mvar::registry` via a `std::sync::Once` hook on first run. No manual registration, marker traits, or changes to `mvar` are needed.

Internally, analysis tracks active streams (`StreamId` + nested `BindPat`) and lowers the body into an IR (`MvarProgram`) consisting of:

- `ops: Vec<StreamOp>` (`Source`, `FlatMap`, `Map`, `Filter`, `Inspect`, `Join`),
- optional `keyed: Option<KeyedReduction>`, and
- terminal `kind: ProgramKind` (`Sum`, `Collect`, `ConditionalReduce`, or `Foreach`).

***

## Synthesis Pass: Generating an Ironbeam Pipeline

Synthesis (`mvar-macros/src/synthesize/ironbeam.rs`) emits calls to `mvar::__private` runtime helpers (`mvar/src/runtime.rs`) instead of raw loops:

1. **Enter pipeline**: `build_recipe` (for `#[mvar_entry]`) or `run_eager` (for `#[mvar]`) calls `MvarCtx::enter_function` to record the active function name and reset the context's `Pipeline`.
2. **Build stream graph**: Each `Source` calls `<gen>::produce(...)`, followed by `flat_map_gen`, `map`, `filter`, `inspect`, and `join_{inner,left,right,full}` according to `ops`.
3. **Apply reductions / sinks**: Emits `sum_per_key` (or `sum_per_key_with_init`) for keyed reductions, then `sum_globally`, `fold_globally`, `foreach`, or collection into the target accumulator.
4. **Wrap execution**:
   - `#[mvar_entry]` attaches a terminal `.output(...)` node and returns a **lazy** `Recipe<T, E>`. Methods such as `.explain()`, `.explain_with(&JobConfig)`, `.plan()`, `.plan_with(&JobConfig)`, `.graph()`, and `.validate()` inspect the Ironbeam graph without executing it or opening streaming sources. Accessing the value (`.run()`, `.unwrap()`, `.as_ref()`, etc.) runs the pipeline through `DirectRunner::run_collect` using the configured `ExecutionMode` (`Sequential` or `Parallel`) and caches the result.
   - `#[mvar]` executes eagerly via `MvarCtx::collect` (`collect_seq` or `collect_par`) when invoked through `bind!`.
5. **Retain type-check body**: Both macros keep a rewritten copy of the original function body (marked `#[allow(dead_code)]`) so standard Rust type checking validates user expressions, field accesses, and `#[scoped]` basis borrows.

***

## Built-ins and Execution Modes

- **Standard library (`mvar::stdlib`, re-exported from `mvar`)**:
  - `range(ctx, min, max)` — half-open integer range `[min, max)` via `source`.
  - `from_seq(ctx, iter)` — any `IntoIterator<Item = T>` via `source`.
  - `read_lines(ctx, filename)` — lazy line-by-line file streaming via `streaming_source`.
  - `select(cond)` — filter or equi-join constraint (supports `#[or_default(var, ...)]` for outer joins).
- **Execution mode**: Create the context with `MvarCtx::new()` (default `ExecutionMode::Sequential`) or `MvarCtx::with_mode(ExecutionMode::Parallel)`.

## Running Tests and Examples

Run the test suite:

```bash
cargo nextest run
# or: task test
# or: cargo test --workspace
```

Run any of the included examples (`linear`, `collect`, `gbk`, `select`, `wordcount`, `explain_pipeline`):

```bash
cargo run -p mvar --example linear
cargo run -p mvar --example collect
cargo run -p mvar --example gbk
cargo run -p mvar --example select
cargo run -p mvar --example wordcount
cargo run -p mvar --example explain_pipeline
# or: task example -- explain_pipeline
```

# Dimensional programming in Rust (`dimrs`)

With `mvar`, you write an operation on one value and the pipeline applies it to
every value in a stream. Inside a pipeline, a variable like `i` in `println!("{i}")`
stands for each integer in a range. This is a *dimensional variable*.

The workspace contains the [`mvar` library](mvar) and its
[procedural macros](mvar-macros). Start with the examples below or go to
the [pipeline reference](docs/pipelines.md) for the macro rules.

## Run your first pipeline

From the workspace root, run [`linear.rs`](mvar/examples/linear.rs).

```sh
cargo run -p mvar --example linear
```

The first part prints the integers 1 through 9. Here it is on its own.

```rust
use mvar::{mvar_entry, range, MvarCtx, Recipe};

#[mvar_entry]
fn printall(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<()> {
    let i = range(ctx, min, max);
    println!("i = {i}");
}

fn main() -> anyhow::Result<()> {
    let ctx = MvarCtx::new();
    let pending = printall(&ctx, 1, 10);
    pending.run()?;
    Ok(())
}
```

`range` is a **generator**. It supplies each integer from `min` up to, but
excluding, `max`. The final `println!` runs once per integer. The result is
`()` because the function only prints.

### When does it run?

`#[mvar_entry]` turns the function into a pipeline builder. Calling it with
a context (`&MvarCtx`) builds a fresh graph and returns a **recipe**.
The call to `.run()` consumes the recipe, executes the pipeline and returns
a `Result`. You can reuse the same context for the next pipeline.

## Return one total

The second part of `linear.rs` replaces the print statement with a **reduction**.
A reduction combines many values into one result.

```rust
#[mvar_entry]
fn sum(ctx: &MvarCtx, min: i64, max: i64) -> Recipe<i64> {
    let i = range(ctx, min, max);
    #[reduce]
    let mut total: i64;
    total += i;
    total
}
```

`#[reduce]` declares one accumulator for the entire call. It starts at
`Default::default()` (zero here). You can supply a starting value with
`let mut total: i64 = 100;` under the same attribute. With the original
zero start, `sum(&ctx, 1, 11).run()?` adds 1 through 10 and returns `55`.

## Transform each value

The following snippets show parts of the examples. Follow the source links
for complete programs, including imports and inputs.

[`collect.rs`](mvar/examples/collect.rs) starts with a vector of integers.
`from_seq` accepts an `IntoIterator` and builds an in-memory source.

```rust
let value = from_seq(ctx, numbers);
let value = value * 2;
```

The second `let` is a **map**. Each input produces one output, so
`[1, 2, 3, 4]` becomes `[2, 4, 6, 8]`. The new binding replaces the previous
one on this stream. You can also call an ordinary Rust function here.

### Collect values into a vector

A reduction can build a collection. Use `.push()` for each item and return
the accumulator from a function with return type `Recipe<Vec<i32>>`.

```rust
#[reduce]
let mut result: Vec<i32>;
result.push(value);
result
```

### Keep only matching values

In `collect.rs`, an `if` guards the push. Only `6` and `8` pass, so the
example prints `[6, 8]`. The same kind of guard works around `+=`.

```rust
if value > 4 {
    result.push(value);
}
```

### Filter between transformations

To filter before another transformation, use `select` on a single stream.
In [`explain_pipeline.rs`](mvar/examples/explain_pipeline.rs), only doubled
values above 100 reach the addition. The second filter keeps multiples of five.

```rust
let value = value * 2;
select(value > 100);
let value = value + 10;
select(value % 5 == 0);
```

## Count items by key

The `fruit_counts` function in [`explain_pipeline.rs`](mvar/examples/explain_pipeline.rs)
counts each distinct fruit name. `#[group_by(name)]` gives each name its own
accumulator. If you run the recipe on the example's five inputs, you get
`("apple", 2)`, `("banana", 2)` and `("cherry", 1)`.

```rust
let name = from_seq(ctx, fruit);
#[group_by(name)]
let mut count: i32;
count += 1;

#[reduce]
let mut result: Vec<(String, i32)>;
result.push((name, count));
result
```

Grouping leaves one value per key. Use a final `#[reduce]` to turn those
values into a single result, here a vector of pairs. A keyed accumulator
supports `+=` and an optional initializer applied once per key.

## Find the most frequent word

[`wordcount.rs`](mvar/examples/wordcount.rs) reads its own source file.
It counts words the same way `fruit_counts` counts names, then keeps the
most frequent word.

### Read a file one line at a time

```rust
let line = read_lines(ctx, filename);
```

`read_lines` opens the file when the pipeline runs. Each line is a `String`
without its line ending. File open and read errors surface through `.run()`.

### Expand each line into words

```rust
let word = from_seq(ctx, line.split(' ').map(str::to_string));
let word = to_lower(word);
```

This `from_seq` depends on `line`. It runs for each line and flattens the
results into one stream of words. The example's `to_lower` helper calls
`word.to_lowercase()`. Splitting on literal spaces leaves punctuation
attached and can produce empty strings.

### Skip empty words when counting

```rust
#[group_by(word)]
let mut count: i32;
if !word.is_empty() {
    count += 1;
}
```

The guard filters out empty strings before grouping. Each remaining word
gets one count across all lines.

### Keep the winning pair

```rust
#[reduce]
let mut best: String;
#[reduce]
let mut best_count: i32;
if count > best_count {
    best = word;
    best_count = count;
}
(best, best_count)
```

This **conditional reduction** updates both accumulators together whenever
a larger count appears. Return them in declaration order. The entry function
returns `Recipe<(String, i32)>`. A tie does not replace the current winner,
so avoid relying on which tied word wins.

## Match two streams

[`gbk.rs`](mvar/examples/gbk.rs) starts with two independent inputs. Each
user is an `(id, name)` pair and each order is an `(id, amount)` pair.
An equality between streams in `select` makes an **inner join**.

```rust
let user = from_seq(ctx, users);
let order = from_seq(ctx, orders);
select(user.0 == order.0);
```

Both variables are now available for each matching pair. Alice has two
orders, Bob has one and Charlie has none. The join produces three pairs.
Independent streams must be joined before you can use them together.
There is no implicit Cartesian product.

### Inspect a pair before counting it

```rust
println!("{user:?} {order:?}");
#[reduce]
let mut count: u64;
count += 1;
count
```

Here the print statement passes each pair through to the reduction.
The example prints the pairs and then `matches = 3`.

### Keep unmatched rows

[`select.rs`](mvar/examples/select.rs) adds an order for 999 with no matching
user. Each variant collects `(user.1, order.1)` and sorts the result after
running. Put `#[or_default(...)]` immediately above the join and name the
variable that **may be missing**.

```rust
#[or_default(order)]
select(user.0 == order.0);
```

| Attribute above the same `select` | Join | Rows in addition to the three matches |
| --- | --- | --- |
| None | Inner | None |
| `#[or_default(order)]` | Left | `("Charlie", 0)` |
| `#[or_default(user)]` | Right | `("", 999)` |
| `#[or_default(user, order)]` | Full | Both extra rows |

Missing values use the variable's `Default` implementation. A subsequent
`count += 1` includes these rows, and a default key can match a real key
in a later join.

### Combine join conditions

Use `&&` or successive `select` calls to join more streams. With
`#[or_default(...)]`, only equality joins are allowed in that statement.
Multiple equalities between the same two sides form a composite key.
Put filters in separate `select` calls before or after the join. To default
an already joined side, list every variable on that side.

## Inspect a plan without running it

Run [`explain_pipeline.rs`](mvar/examples/explain_pipeline.rs) to see how
Ironbeam plans the transformations above.

```rust
let elem = elementwise(&ctx, (1..=100_i32).collect());
let plan = elem.plan()?;
println!("{}", plan.explain());
assert!(!plan.materialized);
assert!(!elem.is_evaluated());
```

`.plan()` returns a `PlanSummary`. Use `.explain()` directly on the recipe
if you only need text. The example shows three plans.

| Function | What to look for |
| --- | --- |
| `elementwise` | Doubling each value and keeping multiples of three run in one streaming stage (`materialized == false`). |
| `fruit_counts` | Grouping needs to bring values together by key (`materialized == true`). |
| `fused_pipeline` | Alternating maps and filters share a streaming stage with the final map to `(value / 100, value)`. |

### Preview a different batch size

```rust
let fused = fused_pipeline(&ctx, (1..=10_000_i32).collect());
let config = JobConfig {
    buffer_budget_elements: 1_024,
    ..JobConfig::default()
};
let plan = fused.plan_with(&config)?;
assert_eq!(plan.batch_limit, 1_024);
assert!(!fused.is_evaluated());
```

`plan_with` and `explain_with` use the supplied `mvar::JobConfig` for that
inspection only. To inspect the logical graph or check it for errors, use
`.graph()?` or `.validate()?`. None of these calls opens a streaming source.

### Access the result

`.is_evaluated()` checks whether a result is cached. Borrowing the result
with `.as_ref()` or checking `.is_ok()` evaluates a pending recipe once and
caches either success or failure. A later `.run()` takes that result without
running the pipeline again.

### Choose an execution mode

`MvarCtx::new()` selects sequential execution. For parallel execution, build
the recipe with `MvarCtx::with_mode(ExecutionMode::Parallel)`.

## Run the examples and tests

```sh
cargo run -p mvar --example linear
cargo run -p mvar --example collect
cargo run -p mvar --example wordcount
cargo run -p mvar --example gbk
cargo run -p mvar --example select
cargo run -p mvar --example explain_pipeline
cargo test --workspace
```

With Task installed, `task example -- collect` runs an example and `task test`
runs `cargo nextest run`. Use `cargo test --doc --workspace` for doctests.

For custom generators, eager execution and details of how the macros
translate these examples, see the [pipeline reference](docs/pipelines.md).

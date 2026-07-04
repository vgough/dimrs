# mvar-rs: Design for Dimensional Programming in Rust via Proc Macros

## Executive Summary

The `mvar` model from [vgough/mvar](https://github.com/vgough/mvar) treats programs as operating over *dimensional variables* — values that simultaneously represent an entire set of possibilities, executing the function body once per combination. In Go this requires an external code-generation tool (the `_mvar` suffix convention) because Go lacks compile-time metaprogramming. In Rust, the same transformation **can be expressed entirely through a proc-macro attribute** (`#[mvar]`) that rewrites a function's AST at compile time using `syn`, `quote`, and `proc-macro2`. No separate code-generation binary or build step is needed.[^1][^2]

The key insight is that a `#[mvar]` attribute macro receives the complete `TokenStream` of the annotated function, can walk and mutate its AST with `syn::visit_mut::VisitMut`, and emits transformed tokens back to the compiler. This is exactly the pattern used by `async`/`await` desugaring and by crates like `#[tokio::main]`. The fundamental limitation is that proc macros **cannot infer types of local variables** — they work purely at the syntactic level. This shapes the design: dimensional-variable identification is based on call-site convention rather than callee identity, and the Rust compiler performs all type inference after macro expansion.[^3][^4][^5][^6][^7]

***

## The Core Execution Model

In mvar, a *dimension* is a tagged multi-value. When a dimensional variable is used in a statement, that statement is conceptually replicated across all values. Independent dimensions form a Cartesian product when used together; dependent dimensions (derived via `let y = 2 * x` where `x` is dimensional) share the same iteration axis. The macro's job is to rewrite sequential-looking code into an [Ironbeam](https://github.com/nhubbard/ironbeam) pipeline — a `Pipeline` + `PCollection<T>` graph — that realizes these semantics.[^8]

Ironbeam is an Apache Beam-inspired data processing framework for Rust providing `PCollection<T>`, a declarative fluent API (`map`, `filter`, `flat_map`, `group_by_key`, `combine_values`, joins, `partition!`, `cogroup_by_key!`), and both sequential (`collect_seq`) and parallel (`collect_par`) execution modes. It is an ideal compilation target because its pipeline graph naturally models dimensional expansion (source = generator, `flat_map` = cartesian product, `filter` = select, `group_by_key` + `combine_values` = reduction, joins = keyed co-group).

***

## Analysis Pass: Identifying Dimensional Variables

The analysis pass is **purely syntactic** — it does not perform any type inference. A `let` binding is identified as a dimensional variable by a **single, crate-agnostic rule**:

> A `let` binding is dimensional if its RHS is a function call whose **first argument is the `MvarCtx` parameter** of the annotated function, and the function is annotated as an mvar function.

The macro reads the annotated function's signature to record the name of the `MvarCtx` parameter (e.g., `ctx`). Any function call — regardless of which crate it comes from — that passes `ctx` as its first argument is a dimensional constructor. This means third-party crates can define their own generators that integrate automatically, with no registration or marker traits required.

```rust
// ctx is MvarCtx param → dimensional, regardless of crate origin
let x = any_crate::range(ctx, 0, 5);        // dimensional
let words = my_lib::tokenize(ctx, &text);    // dimensional

// ctx not the first arg → not dimensional
let z = some_fn(42, ctx);                    // NOT dimensional
let w = other_fn(42);                        // NOT dimensional
```

The analysis pass collects this information into a map binding name to variable metadata.
Dependencies are determined by inspecting whether any identifier in the constructor's non-context arguments is a dimensional variable. 

## Synthesis Pass: Generating an Ironbeam Pipeline

The synthesis pass does **not** emit raw loops. Instead, it generates Ironbeam pipeline construction code. The annotated function is rewritten to:

1. Obtain an Ironbeam `Pipeline` from the MvarCtx.
2. Build one `PCollection<T>` per root dimension (using `from_iter` or a custom source).
3. Chain Ironbeam combinators (`flat_map` for Cartesian products, `filter` for select, `key_by` + `combine_values` for reduction, etc.) to express the relationships between dimensions.
4. Apply non-dimensional "sink" statements as terminal `map` or side-effect combinators.
5. Execute via `collect_seq()` or `collect_par()` and return results.

This means the mvar program becomes a **pipeline graph builder** rather than an imperative loop nest. Ironbeam's planner and runner handle scheduling, parallelism, memory spilling, checkpointing, and metrics automatically.


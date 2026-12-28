//! Lazy pipeline result type returned by `#[mvar_entry]` functions.

use std::cell::{OnceCell, RefCell};
use std::fmt;
use std::rc::Rc;

use crate::ExecutionMode;

type ExplainFn = Box<dyn Fn(&ironbeam::JobConfig) -> anyhow::Result<ironbeam::PlanSummary>>;
type RunnerFn<T, E> = Box<dyn FnOnce() -> Result<T, E>>;

struct PipelineMeta {
    pipeline: ironbeam::Pipeline,
    output_key: String,
    mode: ExecutionMode,
    explain_fn: ExplainFn,
}

/// A lazy result produced by an [`mvar_entry`](crate::mvar_entry) pipeline.
///
/// Calling an `#[mvar_entry]` function builds the Ironbeam pipeline graph
/// without running it, returning a `Recipe<T, E>`. Pipeline inspection
/// methods such as [`explain`](Self::explain), [`plan`](Self::plan),
/// [`graph`](Self::graph), and [`validate`](Self::validate) inspect the graph
/// without executing it.
///
/// Borrowing methods such as [`Self::as_ref`] and [`Self::is_ok`] run a pending
/// pipeline once and cache its `Result<T, E>`. [`Self::run`] consumes the recipe,
/// returning the cached result or executing the pipeline if needed.
#[must_use = "a Recipe pipeline is lazy and does nothing unless run or accessed"]
pub struct Recipe<T, E = anyhow::Error> {
    meta: Option<PipelineMeta>,
    build_error: Option<String>,
    runner: RefCell<Option<RunnerFn<T, E>>>,
    cache: OnceCell<Result<T, E>>,
}

impl<T, E> Recipe<T, E> {
    /// Creates an already-evaluated `Recipe` containing `Ok(value)`.
    pub fn from_ok(value: T) -> Self {
        Self::from_result(Ok(value))
    }

    /// Creates an already-evaluated `Recipe` containing `Err(error)`.
    pub fn from_err(error: E) -> Self {
        Self::from_result(Err(error))
    }

    /// Creates an already-evaluated `Recipe` from an existing `Result<T, E>`.
    pub fn from_result(result: Result<T, E>) -> Self {
        let cache = OnceCell::new();
        let _ = cache.set(result);
        Self {
            meta: None,
            build_error: None,
            runner: RefCell::new(None),
            cache,
        }
    }

    /// Creates an already-evaluated `Err` `Recipe` recording a pipeline build error.
    #[doc(hidden)]
    pub fn from_build_error(error: E, message: String) -> Self {
        let cache = OnceCell::new();
        let _ = cache.set(Err(error));
        Self {
            meta: None,
            build_error: Some(message),
            runner: RefCell::new(None),
            cache,
        }
    }

    /// Wraps a lazy Ironbeam terminal `Output<U>` and a post-collection extractor
    /// into a `Recipe<T, E>`.
    #[doc(hidden)]
    pub fn from_output<U, F>(
        pipeline: ironbeam::Pipeline,
        output: ironbeam::Output<U>,
        mode: ExecutionMode,
        extract: F,
    ) -> Self
    where
        U: ironbeam::Element,
        T: 'static,
        E: 'static,
        F: FnOnce(anyhow::Result<Vec<U>>) -> Result<T, E> + 'static,
    {
        let output_key = output.key().to_owned();
        let output = Rc::new(output);
        let explain_output = Rc::clone(&output);
        let meta = PipelineMeta {
            pipeline,
            output_key,
            mode,
            explain_fn: Box::new(move |config| {
                ironbeam::DirectRunner
                    .explain(&explain_output, config)
                    .map_err(anyhow::Error::from)
            }),
        };
        let runner: Box<dyn FnOnce() -> Result<T, E>> = Box::new(move || {
            let collected = crate::collect_output(&output, mode);
            extract(collected)
        });
        Self {
            meta: Some(meta),
            build_error: None,
            runner: RefCell::new(Some(runner)),
            cache: OnceCell::new(),
        }
    }

    fn force(&self) -> &Result<T, E> {
        self.cache.get_or_init(|| {
            let runner = self
                .runner
                .borrow_mut()
                .take()
                .expect("mvar: Recipe runner already consumed");
            runner()
        })
    }

    fn force_mut(&mut self) -> &mut Result<T, E> {
        let _ = self.force();
        self.cache
            .get_mut()
            .expect("mvar: Recipe cache initialized")
    }

    fn missing_meta_error(&self) -> anyhow::Error {
        if let Some(msg) = &self.build_error {
            anyhow::anyhow!("pipeline failed during build: {msg}")
        } else {
            anyhow::anyhow!("no pipeline attached to this Recipe")
        }
    }

    /// Returns a human-readable explanation of the Ironbeam execution plan
    /// without running the pipeline.
    pub fn explain(&self) -> anyhow::Result<String> {
        self.plan().map(|summary| summary.explain())
    }

    /// Returns a human-readable explanation of the Ironbeam execution plan
    /// using an explicit [`JobConfig`](ironbeam::JobConfig), without running the
    /// pipeline.
    pub fn explain_with(&self, config: &ironbeam::JobConfig) -> anyhow::Result<String> {
        self.plan_with(config).map(|summary| summary.explain())
    }

    /// Lowers the pipeline to an Ironbeam [`PlanSummary`](ironbeam::PlanSummary)
    /// without running it.
    pub fn plan(&self) -> anyhow::Result<ironbeam::PlanSummary> {
        let meta = self
            .meta
            .as_ref()
            .ok_or_else(|| self.missing_meta_error())?;
        (meta.explain_fn)(&meta.mode.job_config())
    }

    /// Lowers the pipeline to an Ironbeam [`PlanSummary`](ironbeam::PlanSummary)
    /// using an explicit [`JobConfig`](ironbeam::JobConfig), without running the
    /// pipeline. The configuration applies only to this plan. [`Self::run`]
    /// still uses the execution mode selected when building the recipe.
    ///
    /// ```
    /// use mvar::{from_seq, mvar_entry, select, JobConfig, MvarCtx, Recipe};
    ///
    /// #[mvar_entry]
    /// fn doubles(ctx: &MvarCtx, numbers: Vec<i32>) -> Recipe<Vec<i32>> {
    ///     let value = from_seq(ctx, numbers);
    ///     let value = value * 2;
    ///     select(value > 4);
    ///     #[reduce]
    ///     let mut result: Vec<i32>;
    ///     result.push(value);
    ///     result
    /// }
    ///
    /// fn main() -> anyhow::Result<()> {
    ///     let pending = doubles(&MvarCtx::new(), (1..=10_000).collect());
    ///     let config = JobConfig {
    ///         buffer_budget_elements: 1_024,
    ///         ..JobConfig::default()
    ///     };
    ///     let plan = pending.plan_with(&config)?;
    ///     assert_eq!(plan.batch_limit, 1_024);
    ///     assert!(!plan.materialized);
    ///     assert!(!pending.is_evaluated());
    ///     Ok(())
    /// }
    /// ```
    pub fn plan_with(&self, config: &ironbeam::JobConfig) -> anyhow::Result<ironbeam::PlanSummary> {
        let meta = self
            .meta
            .as_ref()
            .ok_or_else(|| self.missing_meta_error())?;
        (meta.explain_fn)(config)
    }

    /// Returns a reference to the underlying Ironbeam [`Pipeline`](ironbeam::Pipeline),
    /// if this `Recipe` wraps a pipeline.
    pub fn pipeline(&self) -> Option<&ironbeam::Pipeline> {
        self.meta.as_ref().map(|m| &m.pipeline)
    }

    /// Returns the stable key of the pipeline's terminal output node, if any.
    pub fn output_key(&self) -> Option<&str> {
        self.meta.as_ref().map(|m| m.output_key.as_str())
    }

    /// Returns the configured [`ExecutionMode`] for this pipeline, if any.
    pub fn execution_mode(&self) -> Option<ExecutionMode> {
        self.meta.as_ref().map(|m| m.mode)
    }

    /// Snapshots and returns the logical Ironbeam [`Graph`](ironbeam::Graph)
    /// without running the pipeline.
    pub fn graph(&self) -> anyhow::Result<ironbeam::Graph> {
        let meta = self
            .meta
            .as_ref()
            .ok_or_else(|| self.missing_meta_error())?;
        let (graph, _) = meta.pipeline.snapshot()?;
        Ok(graph)
    }

    /// Validates the underlying Ironbeam graph with [`DirectRunner`](ironbeam::DirectRunner)
    /// without running the pipeline.
    pub fn validate(&self) -> anyhow::Result<()> {
        let graph = self.graph()?;
        ironbeam::DirectRunner.validate(&graph)?;
        Ok(())
    }

    /// Returns `true` if a result is cached, including an error from building
    /// the pipeline. This check never triggers execution.
    pub fn is_evaluated(&self) -> bool {
        self.cache.get().is_some()
    }

    /// Executes the pipeline if not already evaluated, consuming `self` and
    /// returning the `Result<T, E>`.
    pub fn run(self) -> Result<T, E> {
        if let Some(res) = self.cache.into_inner() {
            return res;
        }
        let runner = self
            .runner
            .into_inner()
            .expect("mvar: Recipe runner already consumed");
        runner()
    }

    /// Alias for [`run`](Self::run).
    pub fn into_result(self) -> Result<T, E> {
        self.run()
    }

    /// Evaluates the pipeline if needed and returns `Result<&T, &E>`.
    pub fn as_ref(&self) -> Result<&T, &E> {
        self.force().as_ref()
    }

    /// Evaluates the pipeline if needed and returns `Result<&mut T, &mut E>`.
    pub fn as_mut(&mut self) -> Result<&mut T, &mut E> {
        self.force_mut().as_mut()
    }

    /// Evaluates the pipeline if needed and returns `true` if the result is `Ok`.
    pub fn is_ok(&self) -> bool {
        self.force().is_ok()
    }

    /// Evaluates the pipeline if needed and returns `true` if the result is `Err`.
    pub fn is_err(&self) -> bool {
        self.force().is_err()
    }

    /// Evaluates the pipeline if needed and returns `true` if the result is `Ok`
    /// and the value inside matches `f`.
    pub fn is_ok_and(&self, f: impl FnOnce(&T) -> bool) -> bool {
        self.as_ref().is_ok_and(f)
    }

    /// Evaluates the pipeline if needed and returns `true` if the result is `Err`
    /// and the error inside matches `f`.
    pub fn is_err_and(&self, f: impl FnOnce(&E) -> bool) -> bool {
        self.as_ref().is_err_and(f)
    }

    /// Runs the pipeline if needed and converts into `Option<T>`.
    pub fn ok(self) -> Option<T> {
        self.run().ok()
    }

    /// Runs the pipeline if needed and converts into `Option<E>`.
    pub fn err(self) -> Option<E> {
        self.run().err()
    }

    /// Runs the pipeline if needed and returns the contained `Ok` value, panicking on `Err`.
    #[track_caller]
    pub fn unwrap(self) -> T
    where
        E: fmt::Debug,
    {
        self.run().unwrap()
    }

    /// Runs the pipeline if needed and returns the contained `Ok` value, panicking with `msg` on `Err`.
    #[track_caller]
    pub fn expect(self, msg: &str) -> T
    where
        E: fmt::Debug,
    {
        self.run().expect(msg)
    }

    /// Runs the pipeline if needed and returns the contained `Err` value, panicking on `Ok`.
    #[track_caller]
    pub fn unwrap_err(self) -> E
    where
        T: fmt::Debug,
    {
        self.run().unwrap_err()
    }

    /// Runs the pipeline if needed and returns the contained `Err` value, panicking with `msg` on `Ok`.
    #[track_caller]
    pub fn expect_err(self, msg: &str) -> E
    where
        T: fmt::Debug,
    {
        self.run().expect_err(msg)
    }

    /// Runs the pipeline if needed and returns the contained `Ok` value or `default`.
    pub fn unwrap_or(self, default: T) -> T {
        self.run().unwrap_or(default)
    }

    /// Runs the pipeline if needed and returns the contained `Ok` value or computes it from `op`.
    pub fn unwrap_or_else<F: FnOnce(E) -> T>(self, op: F) -> T {
        self.run().unwrap_or_else(op)
    }

    /// Runs the pipeline if needed and returns the contained `Ok` value or `T::default()`.
    pub fn unwrap_or_default(self) -> T
    where
        T: Default,
    {
        self.run().unwrap_or_default()
    }

    /// Evaluates the pipeline if needed, calls `f` with a reference to the contained value if `Ok`,
    /// and returns `self` with the cached result intact.
    pub fn inspect<F: FnOnce(&T)>(self, f: F) -> Self {
        if let Ok(v) = self.as_ref() {
            f(v);
        }
        self
    }

    /// Evaluates the pipeline if needed, calls `f` with a reference to the contained error if `Err`,
    /// and returns `self` with the cached result intact.
    pub fn inspect_err<F: FnOnce(&E)>(self, f: F) -> Self {
        if let Err(e) = self.as_ref() {
            f(e);
        }
        self
    }

    /// Runs the pipeline if needed and maps a `Result<T, E>` to `Result<U, E>` by applying `op` to `Ok`.
    pub fn map<U, F: FnOnce(T) -> U>(self, op: F) -> Result<U, E> {
        self.run().map(op)
    }

    /// Runs the pipeline if needed and maps a `Result<T, E>` to `Result<T, F>` by applying `op` to `Err`.
    pub fn map_err<F, O: FnOnce(E) -> F>(self, op: O) -> Result<T, F> {
        self.run().map_err(op)
    }

    /// Runs the pipeline if needed and returns `default` on `Err`, or applies `f` to `Ok`.
    pub fn map_or<U, F: FnOnce(T) -> U>(self, default: U, f: F) -> U {
        self.run().map_or(default, f)
    }

    /// Runs the pipeline if needed and applies `default` on `Err` or `f` on `Ok`.
    pub fn map_or_else<U, D: FnOnce(E) -> U, F: FnOnce(T) -> U>(self, default: D, f: F) -> U {
        self.run().map_or_else(default, f)
    }

    /// Runs the pipeline if needed and calls `op` if `Ok`, otherwise returns the `Err`.
    pub fn and_then<U, F: FnOnce(T) -> Result<U, E>>(self, op: F) -> Result<U, E> {
        self.run().and_then(op)
    }

    /// Runs the pipeline if needed and calls `op` if `Err`, otherwise returns the `Ok`.
    pub fn or_else<F, O: FnOnce(E) -> Result<T, F>>(self, op: O) -> Result<T, F> {
        self.run().or_else(op)
    }
}

impl<T, E> From<Recipe<T, E>> for Result<T, E> {
    fn from(recipe: Recipe<T, E>) -> Self {
        recipe.run()
    }
}

impl<T, E> From<Result<T, E>> for Recipe<T, E> {
    fn from(result: Result<T, E>) -> Self {
        Self::from_result(result)
    }
}

impl<T: fmt::Debug, E: fmt::Debug> fmt::Debug for Recipe<T, E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(res) = self.cache.get() {
            f.debug_struct("Recipe")
                .field("evaluated", &true)
                .field("result", res)
                .finish()
        } else {
            f.debug_struct("Recipe")
                .field("evaluated", &false)
                .field("output_key", &self.output_key())
                .field("mode", &self.execution_mode())
                .finish()
        }
    }
}

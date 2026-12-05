use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use ironbeam::DirectCollectExt;
use mvar::{
    bind, from_seq, mvar, mvar_entry, mvar_generator, read_lines, streaming_source,
    ExecutionMode, JobConfig, MvarCtx, PCollection, Recipe,
};

static NEXT_TEMP_ID: AtomicUsize = AtomicUsize::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "mvar_read_lines_{prefix}_{}_{id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn child(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    fn write_bytes(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.child(name);
        fs::write(&path, bytes).expect("write temp file");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn path_str(path: &Path) -> &str {
    path.to_str().expect("temp path is valid UTF-8")
}

#[mvar_entry]
fn collect_file_lines(ctx: &MvarCtx, filename: &str) -> Recipe<Vec<String>> {
    let line = read_lines(ctx, filename);
    #[scoped(filename)]
    let mut lines: Vec<String>;
    lines.push(line);
    lines
}

#[mvar_entry]
fn collect_file_lines_direct_ref(ctx: &MvarCtx, filename: &str) -> Recipe<Vec<String>> {
    let line = read_lines(ctx, filename);
    #[scoped(filename)]
    let mut lines: Vec<_>;
    lines.push(line);
    lines
}

#[mvar]
fn collect_file_lines_bound(ctx: &MvarCtx, filename: &str) -> Vec<String> {
    let line = read_lines(ctx, filename);
    #[scoped(filename)]
    let mut lines: Vec<String>;
    lines.push(line);
    lines
}

#[mvar_entry]
fn top_word_in_file(ctx: &MvarCtx, filename: &str) -> Recipe<(String, i32)> {
    let line = read_lines(ctx, filename);
    let word = from_seq(ctx, line.split(' ').map(str::to_lowercase));

    #[scoped(word)]
    let mut count: i32;
    if !word.is_empty() {
        count += 1;
    }

    #[scoped(filename)]
    let mut best: String;
    #[scoped(filename)]
    let mut best_count: i32;
    if count > best_count {
        best = word;
        best_count = count;
    }

    (best, best_count)
}

#[mvar_entry]
fn collect_lines_from_paths(ctx: &MvarCtx, paths: Vec<String>) -> Recipe<Vec<String>> {
    let path = from_seq(ctx, paths);
    let line = read_lines(ctx, &path);
    #[scoped(paths)]
    let mut out: Vec<String>;
    out.push(line);
    out
}

#[test]
fn read_lines_handles_line_endings_blank_and_empty_files() {
    let dir = TempDir::new("line_endings");
    let mixed = dir.write_bytes("mixed.txt", b"alpha\r\nbeta\n\ngamma");
    let empty = dir.write_bytes("empty.txt", b"");

    for mode in [ExecutionMode::Sequential, ExecutionMode::Parallel] {
        let ctx = MvarCtx::with_mode(mode);

        let lines = collect_file_lines(&ctx, path_str(&mixed)).run().unwrap();
        assert_eq!(lines, vec!["alpha", "beta", "", "gamma"]);

        let direct_lines = collect_file_lines_direct_ref(&ctx, path_str(&mixed))
            .run()
            .unwrap();
        assert_eq!(direct_lines, vec!["alpha", "beta", "", "gamma"]);

        let empty_lines = collect_file_lines(&ctx, path_str(&empty)).run().unwrap();
        assert!(empty_lines.is_empty());
    }
}

#[test]
fn read_lines_is_lazy_until_run() {
    let dir = TempDir::new("lazy");
    let future_path = dir.child("created_later.txt");
    assert!(!future_path.exists());

    let ctx = MvarCtx::new();
    let recipe = collect_file_lines(&ctx, path_str(&future_path));

    assert!(!recipe.is_evaluated());
    assert!(!future_path.exists());

    let plan = recipe.plan().unwrap();
    assert!(plan.source_len_hint.is_none());
    assert!(!plan.materialized);
    assert!(recipe.explain().unwrap().contains("streaming"));
    let _ = recipe.graph().unwrap();
    recipe.validate().unwrap();
    assert!(!recipe.is_evaluated());

    fs::write(&future_path, "one\ntwo\nthree\n").unwrap();
    assert_eq!(recipe.run().unwrap(), vec!["one", "two", "three"]);
}

#[test]
fn read_lines_propagates_open_and_utf8_errors_at_runtime() {
    let dir = TempDir::new("errors");
    let missing = dir.child("does_not_exist.txt");
    let bad_utf8 = dir.write_bytes("bad_utf8.txt", b"ok\n\xff\xfe\n");

    let ctx = MvarCtx::new();

    let missing_recipe = collect_file_lines(&ctx, path_str(&missing));
    let missing_err = missing_recipe.run().unwrap_err();
    assert!(
        missing_err.to_string().contains(path_str(&missing)),
        "expected missing path in error, got: {missing_err}"
    );

    let utf8_recipe = collect_file_lines(&ctx, path_str(&bad_utf8));
    let utf8_err = utf8_recipe.run().unwrap_err();
    assert!(
        utf8_err.to_string().contains(path_str(&bad_utf8)),
        "expected invalid UTF-8 file path in error, got: {utf8_err}"
    );
}

#[test]
fn read_lines_wordcount_sequential_and_parallel_agree() {
    let dir = TempDir::new("wordcount");
    let file = dir.write_bytes(
        "words.txt",
        b"Rust mvar rust\n  RUST   ironbeam  mvar \nrust pipeline\n",
    );

    let seq_ctx = MvarCtx::with_mode(ExecutionMode::Sequential);
    assert_eq!(
        top_word_in_file(&seq_ctx, path_str(&file)).run().unwrap(),
        ("rust".to_string(), 4)
    );

    let par_ctx = MvarCtx::with_mode(ExecutionMode::Parallel);
    assert_eq!(
        top_word_in_file(&par_ctx, path_str(&file)).run().unwrap(),
        ("rust".to_string(), 4)
    );
}

#[test]
fn read_lines_works_with_bind_direct_call_and_flat_map() {
    let dir = TempDir::new("invocations");
    let file1 = dir.write_bytes("f1.txt", b"first\nsecond\n");
    let file2 = dir.write_bytes("f2.txt", b"third\n");

    let ctx = MvarCtx::new();

    let bound = bind!(collect_file_lines_bound);
    assert_eq!(bound(&ctx, path_str(&file1)), vec!["first", "second"]);

    // Direct call outside an #[mvar] pipeline returns the first line.
    assert_eq!(read_lines(&ctx, path_str(&file1)), "first");

    let all = collect_lines_from_paths(
        &ctx,
        vec![path_str(&file1).to_string(), path_str(&file2).to_string()],
    )
    .run()
    .unwrap();
    assert_eq!(all, vec!["first", "second", "third"]);
}

#[test]
fn read_lines_streams_in_bounded_batches() {
    let dir = TempDir::new("batches");
    let expected: Vec<String> = (0..25).map(|i| format!("line-{i}")).collect();
    let file = dir.write_bytes("lines.txt", expected.join("\n").as_bytes());

    let ctx = MvarCtx::new();
    let coll = read_lines::produce(&ctx, path_str(&file));
    let config = JobConfig {
        buffer_budget_elements: 1,
        ..JobConfig::default()
    };
    let (lines, handle) = coll.collect_with(&config).unwrap();
    let metrics = handle.metrics();
    assert_eq!(metrics.peak_batch_elements, 1);
    assert_eq!(metrics.batches, 25);
    assert_eq!(lines, expected);
}

#[cfg(unix)]
#[test]
fn read_lines_streams_incrementally_from_fifo() {
    let dir = TempDir::new("fifo");
    let fifo_path = dir.child("stream.fifo");
    let status = std::process::Command::new("mkfifo")
        .arg(&fifo_path)
        .status()
        .expect("run mkfifo");
    assert!(status.success(), "mkfifo failed with {status}");

    let (tx, rx) = mpsc::channel::<()>();
    let writer_path = fifo_path.clone();
    let writer = std::thread::spawn(move || {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .open(&writer_path)
            .expect("open FIFO for writing");
        writeln!(file, "first").expect("write first line");
        file.flush().expect("flush first line");

        // Wait until the pipeline has already read and processed "first"
        // before sending "second" or closing the pipe (EOF).
        rx.recv_timeout(Duration::from_secs(5))
            .expect("reader did not process first line before second line or EOF");

        writeln!(file, "second").expect("write second line");
        file.flush().expect("flush second line");
    });

    let ctx = MvarCtx::new();
    let coll = read_lines::produce(&ctx, path_str(&fifo_path))
        .map_named("signal_on_first", move |line: String| {
            if line == "first" {
                let _ = tx.send(());
            }
            line
        })
        .unwrap();

    let config = JobConfig {
        buffer_budget_elements: 1,
        ..JobConfig::default()
    };
    let (lines, _handle) = coll.collect_with(&config).unwrap();
    writer.join().expect("FIFO writer thread panicked");

    assert_eq!(lines, vec!["first", "second"]);
}

#[derive(Clone)]
struct CountingIter {
    next_val: u64,
    limit: u64,
    produced: Arc<AtomicUsize>,
}

impl Iterator for CountingIter {
    type Item = Result<u64, std::convert::Infallible>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.next_val >= self.limit {
            return None;
        }
        let val = self.next_val;
        self.next_val += 1;
        self.produced.fetch_add(1, Ordering::SeqCst);
        Some(Ok(val))
    }
}

#[mvar_generator]
fn counting_stream(
    ctx: &MvarCtx,
    limit: u64,
    opened: Arc<AtomicUsize>,
    produced: Arc<AtomicUsize>,
) -> PCollection<u64> {
    streaming_source(ctx, format!("counting_stream:{limit}"), move || {
        opened.fetch_add(1, Ordering::SeqCst);
        Ok(CountingIter {
            next_val: 0,
            limit,
            produced: Arc::clone(&produced),
        })
    })
}

#[test]
fn streaming_source_custom_generator_pulls_one_element_at_a_time() {
    let opened = Arc::new(AtomicUsize::new(0));
    let produced = Arc::new(AtomicUsize::new(0));
    let consumed = Arc::new(AtomicUsize::new(0));

    let ctx = MvarCtx::new();
    let coll = counting_stream::produce(&ctx, 10, Arc::clone(&opened), Arc::clone(&produced));
    assert_eq!(opened.load(Ordering::SeqCst), 0);
    assert_eq!(produced.load(Ordering::SeqCst), 0);

    let produced_check = Arc::clone(&produced);
    let consumed_check = Arc::clone(&consumed);
    let mapped = coll
        .map_named("verify_one_at_a_time", move |val: u64| {
            let p = produced_check.load(Ordering::SeqCst);
            let c = consumed_check.fetch_add(1, Ordering::SeqCst);
            assert_eq!(
                p,
                c + 1,
                "expected on-demand pull of 1 element at a time (produced={p}, consumed={c})"
            );
            val
        })
        .unwrap();

    let config = JobConfig {
        buffer_budget_elements: 1,
        ..JobConfig::default()
    };
    let (values, handle) = mapped.collect_with(&config).unwrap();
    assert_eq!(opened.load(Ordering::SeqCst), 1);
    assert_eq!(produced.load(Ordering::SeqCst), 10);
    assert_eq!(consumed.load(Ordering::SeqCst), 10);
    assert_eq!(handle.metrics().peak_batch_elements, 1);
    assert_eq!(values, (0..10).collect::<Vec<_>>());
}

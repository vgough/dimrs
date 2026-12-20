//! Word-count example, equivalent to the Go `mvar/examples/wordcount` program.
//!
//! Counts words across all lines of a file, groups by lowercase word, and
//! returns the most frequent word and its count.
//!
//! ```bash
//! cargo run --example wordcount
//! ```

use mvar::{from_seq, mvar_entry, read_lines, MvarCtx, Recipe};

fn main() -> anyhow::Result<()> {
    let ctx = MvarCtx::new();
    let filename = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/wordcount.rs");

    let (word, count) = top_word(&ctx, filename).run()?;
    println!("most common word = {word:?}, count = {count}");
    Ok(())
}

#[mvar_entry]
fn top_word(ctx: &MvarCtx, filename: &str) -> Recipe<(String, i32)> {
    // read_lines is a generator - the output has more dimensions than the input.
    // Given a single filename, the result is a string representing all possible lines of the file.
    let line = read_lines(ctx, filename);
    // from_seq is a generator - the output has more dimensions than the input.
    // 'word' represents all possible words from all possible lines.
    let word = from_seq(ctx, line.split(' ').map(str::to_string));
    // to_lower is a pure function, the input and output have the same dimension.
    let word = to_lower(word);

    // Reduce to get a count per word. Grouping by unique word
    // creates a partial reduction.
    #[group_by(word)]
    let mut count: i32;
    if !word.is_empty() {
        count += 1;
    }

    // Reduce again globally across the whole function call
    // to get the most frequent word.
    #[reduce]
    let mut best: String;
    #[reduce]
    let mut best_count: i32;
    if count > best_count {
        best = word;
        best_count = count;
    }

    // Return the reduced values - an mvar_entry can only return 0-dimensional values.
    (best, best_count)
}

fn to_lower(word: String) -> String {
    word.to_lowercase()
}

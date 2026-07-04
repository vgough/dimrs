//! Word-count example, equivalent to the Go `mvar/examples/wordcount` program.
//!
//! Counts words across all lines of a file, groups by lowercase word, and
//! returns the most frequent word and its count. The body of [`top_word`] is
//! written as sequential mvar code; once `#[mvar]` expansion is implemented it
//! will compile to an Ironbeam pipeline.
//!
//! ```bash
//! cargo run --example wordcount
//! ```

use mvar::{bind, from_seq, mvar, read_lines, reduction, singleton, MvarCtx};

fn main() {
    let top_word = bind!(top_word);
    let ctx = MvarCtx::new();
    let filename = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/wordcount.rs");

    match top_word(&ctx, filename) {
        Ok((word, count)) => {
            println!("most common word = {word:?}, count = {count}");
        }
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    }
}

#[mvar]
fn top_word(ctx: &MvarCtx, filename: &str) -> Result<(String, i32), std::io::Error> {
    let line = read_lines(ctx, filename)?;
    let word = from_seq(ctx, line.split(' ').map(str::to_string));
    let word = to_lower(word);

    // Reduce to get a count per word.
    let mut count = reduction(&word, 0);
    if !word.is_empty() {
        count += 1;
    }

    // And flatten to a singleton to get the most frequent word.
    let mut best = singleton(String::new());
    let mut best_count = singleton(0);
    if count > best_count {
        best = word;
        best_count = count;
    }

    Ok((best, best_count))
}

fn to_lower(word: String) -> String {
    word.to_lowercase()
}

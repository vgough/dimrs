//! Link-time registry of mvar functions and producers.
//!
//! Every `#[mvar_entry]` / `#[mvar]` function and every `#[mvar_generator]`
//! producer registers itself here the first time it runs, via a `LazyLock`
//! hook emitted by the macro. This lets `mvar` (and user code) introspect and
//! validate what's linked into the binary without needing a compile-time
//! list of known generators — any crate can define new ones.

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

/// A registered `#[mvar_entry]` / `#[mvar]` function.
#[derive(Clone, Copy, Debug)]
pub struct FunctionEntry {
    /// Fully-qualified registry key, e.g. `wordcount::top_word`.
    pub name: &'static str,
}

/// A registered `#[mvar_generator]` producer.
#[derive(Clone, Copy, Debug)]
pub struct ProducerEntry {
    /// Fully-qualified registry key, e.g. `mvar::stdlib::range`.
    pub name: &'static str,
}

struct Registry {
    functions: HashMap<&'static str, FunctionEntry>,
    producers: HashMap<&'static str, ProducerEntry>,
}

impl Registry {
    fn new() -> Self {
        Self {
            functions: HashMap::new(),
            producers: HashMap::new(),
        }
    }
}

static REGISTRY: OnceLock<RwLock<Registry>> = OnceLock::new();

fn registry() -> &'static RwLock<Registry> {
    REGISTRY.get_or_init(|| RwLock::new(Registry::new()))
}

/// Registers a function entry. Called from macro-generated startup hooks.
#[doc(hidden)]
pub fn register_function(entry: FunctionEntry) {
    registry()
        .write()
        .expect("mvar registry lock poisoned")
        .functions
        .insert(entry.name, entry);
}

/// Registers a producer entry. Called from macro-generated startup hooks.
#[doc(hidden)]
pub fn register_producer(entry: ProducerEntry) {
    registry()
        .write()
        .expect("mvar registry lock poisoned")
        .producers
        .insert(entry.name, entry);
}

/// Returns the registered function entry for `name`, if any.
pub fn get_function(name: &str) -> Option<FunctionEntry> {
    registry()
        .read()
        .expect("mvar registry lock poisoned")
        .functions
        .get(name)
        .copied()
}

/// Returns the registered producer entry for `name`, if any.
pub fn get_producer(name: &str) -> Option<ProducerEntry> {
    registry()
        .read()
        .expect("mvar registry lock poisoned")
        .producers
        .get(name)
        .copied()
}

/// Returns all registered function names.
pub fn list_functions() -> Vec<&'static str> {
    let mut names: Vec<_> = registry()
        .read()
        .expect("mvar registry lock poisoned")
        .functions
        .keys()
        .copied()
        .collect();
    names.sort_unstable();
    names
}

/// Returns all registered producer names.
pub fn list_producers() -> Vec<&'static str> {
    let mut names: Vec<_> = registry()
        .read()
        .expect("mvar registry lock poisoned")
        .producers
        .keys()
        .copied()
        .collect();
    names.sort_unstable();
    names
}

/// Asserts that a function is registered; panics with a helpful message if not.
pub fn expect_function(name: &str) {
    if get_function(name).is_none() {
        panic!(
            "bind!: no registered mvar function {name:?}. \
             Ensure the function is annotated with #[mvar_entry] or #[mvar] and this crate was linked."
        );
    }
}

/// Asserts that a producer is registered; panics with a helpful message if not.
pub fn expect_producer(name: &str) {
    if get_producer(name).is_none() {
        panic!(
            "no registered mvar generator {name:?}. \
             Ensure the function is annotated with #[mvar_generator] and this crate was linked."
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_functions_is_sorted() {
        let names = list_functions();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        assert_eq!(names, sorted);
    }
}

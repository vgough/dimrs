//! Link-time registry of mvar functions and producers.

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

/// A registered `#[mvar]` entry function.
#[derive(Clone, Copy, Debug)]
pub struct FunctionEntry {
    /// Fully-qualified registry key, e.g. `wordcount::top_word`.
    pub name: &'static str,
}

/// A registered generated producer.
#[derive(Clone, Copy, Debug)]
pub struct ProducerEntry {
    /// Fully-qualified registry key, e.g. `wordcount::__mvar_top_word::word_adapter`.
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
             Ensure the function is annotated with #[mvar] and this crate was linked."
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

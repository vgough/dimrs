//! Link-time registry of mvar generators.
//!
//! Every `#[mvar_generator]` producer registers itself here the first time it
//! runs, via a `LazyLock` hook emitted by the macro. This lets `mvar` (and
//! user code) introspect and validate what's linked into the binary without
//! needing a compile-time list of known generators — any crate can define new
//! ones. Entry / `#[mvar]` functions are not registered here; Ironbeam tracks
//! pipeline nodes directly.

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

/// A registered `#[mvar_generator]` producer.
#[derive(Clone, Copy, Debug)]
pub struct ProducerEntry {
    /// Fully-qualified registry key, e.g. `mvar::stdlib::range`.
    pub name: &'static str,
}

struct Registry {
    producers: HashMap<&'static str, ProducerEntry>,
}

impl Registry {
    fn new() -> Self {
        Self {
            producers: HashMap::new(),
        }
    }
}

static REGISTRY: OnceLock<RwLock<Registry>> = OnceLock::new();

fn registry() -> &'static RwLock<Registry> {
    REGISTRY.get_or_init(|| RwLock::new(Registry::new()))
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

/// Ensures `name` is registered once using the caller's static `Once`.
#[doc(hidden)]
pub fn ensure_registered(once: &'static std::sync::Once, name: &'static str) {
    once.call_once(|| register_producer(ProducerEntry { name }));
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
    fn list_producers_is_sorted() {
        let names = list_producers();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        assert_eq!(names, sorted);
    }
}

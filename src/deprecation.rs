//! Deprecation notices (Symfony's `trigger_deprecation()`).

use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};

/// Receives deprecation messages.
pub type DeprecationHandler = Arc<dyn Fn(&str) + Send + Sync>;

fn triggered() -> &'static Mutex<HashSet<String>> {
    static SET: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    SET.get_or_init(Mutex::default)
}

/// The default handler: prints `Deprecated: <message>` to stderr, once per message.
pub fn default_handler() -> DeprecationHandler {
    Arc::new(|message: &str| trigger_deprecation(message))
}

/// Reports a deprecation to stderr, once per distinct message per process.
pub fn trigger_deprecation(message: &str) {
    if triggered().lock().unwrap().insert(message.to_owned()) {
        eprintln!("Deprecated: {}", message);
    }
}

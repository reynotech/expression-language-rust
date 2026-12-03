//! The wall clock used by `time()`, `mktime()`, `strtotime('now')` and the
//! JavaScript dialect's `now()` built-in.
//!
//! On most targets this is `std::time::SystemTime`. `wasm32-unknown-unknown`
//! has no system clock (`SystemTime::now()` panics there), so on that target
//! the host must install one with [`set_time_source`]; until then the
//! functions return a [`Error::Runtime`] instead of panicking.

use crate::error::{Error, Result};
use std::sync::OnceLock;

type Source = Box<dyn Fn() -> f64 + Send + Sync>;

static SOURCE: OnceLock<Source> = OnceLock::new();

/// Installs the process-wide time source: a function returning the current
/// time as milliseconds since the Unix epoch (what JavaScript's `Date.now()`
/// returns). It can be set once; the function may be useful on any target,
/// for instance to freeze time in tests.
///
/// Returns an error when a time source was already installed.
pub fn set_time_source(source: impl Fn() -> f64 + Send + Sync + 'static) -> Result<()> {
    SOURCE
        .set(Box::new(source))
        .map_err(|_| Error::Logic("The time source was already set.".into()))
}

/// Milliseconds since the Unix epoch.
pub fn now_millis() -> Result<i64> {
    if let Some(source) = SOURCE.get() {
        return Ok(source().floor() as i64);
    }
    system_now_millis()
}

/// Seconds since the Unix epoch.
pub fn now_seconds() -> Result<i64> {
    Ok(now_millis()?.div_euclid(1000))
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
fn system_now_millis() -> Result<i64> {
    use std::time::{SystemTime, UNIX_EPOCH};
    Ok(match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_millis() as i64,
        Err(e) => -(e.duration().as_millis() as i64),
    })
}

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
fn system_now_millis() -> Result<i64> {
    Err(Error::Runtime(
        "No system clock is available on this target; install one with expression_language::clock::set_time_source()."
            .into(),
    ))
}

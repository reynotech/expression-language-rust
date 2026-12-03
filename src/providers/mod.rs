//! Optional function providers (math, string, array, date).
//!
//! Each provider is a 1:1 port of the TypeScript package's provider of the same
//! name, but the functions behave like the real PHP 8 ones (argument coercion,
//! `TypeError`/`ValueError` messages, return types...).
//!
//! The compiled form of every function is `name(args)` (no leading backslash).

mod args;
mod array;
mod date;
mod math;
mod strings;
mod strtotime;
mod zones;

pub use array::ArrayProvider;
pub use date::DateProvider;
pub use math::MathProvider;
pub use strings::StringProvider;

use crate::function::ExpressionFunction;
use crate::value::{Value, Values};
use crate::Result;

/// Builds a function whose compiled form is `name(arg, arg)`.
pub(crate) fn php_function<E>(name: &'static str, evaluator: E) -> ExpressionFunction
where
    E: Fn(&[Value]) -> Result<Value> + Send + Sync + 'static,
{
    let function = ExpressionFunction::new(
        name,
        move |args| format!("{}({})", name, args.join(", ")),
        move |_: &Values, args: &[Value]| evaluator(args),
    );
    match crate::signatures::provider(name) {
        Some(signature) => function.with_signature(signature),
        None => function,
    }
}

/// Lossy conversion of PHP (byte) strings back to Rust strings.
pub(crate) fn bytes_to_string(bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    }
}

//! A Rust port of the [Symfony ExpressionLanguage] component.
//!
//! It parses and evaluates small expressions with PHP semantics:
//!
//! ```
//! use expression_language::{ExpressionLanguage, Value, Values};
//!
//! let el = ExpressionLanguage::new();
//! let mut vars = Values::new();
//! vars.insert("price".into(), Value::Int(120));
//! assert_eq!(
//!     el.evaluate("price > 100 ? 'big' : 'small'", &vars).unwrap(),
//!     Value::String("big".into())
//! );
//! ```
//!
//! Expressions can also be *compiled* to PHP source (like Symfony does),
//! linted, and extended with custom functions via [`ExpressionFunction`].
//!
//! Three [`Dialect`]s are available: `Php` (Symfony, the default), `Js` (the
//! TypeScript port) and `Strict`, which converts nothing implicitly and is meant
//! for business rules (`docs/strict-dialect.md`).
//!
//! [Symfony ExpressionLanguage]: https://symfony.com/doc/current/components/expression_language.html

#![forbid(unsafe_code)]
#![allow(
    clippy::needless_range_loop,
    clippy::collapsible_match,
    clippy::question_mark,
    clippy::format_in_format_args
)]

pub mod analysis;
pub mod cache;
pub mod clock;
pub mod compiled;
pub mod compiler;
pub mod constant;
pub mod deprecation;
pub mod diagnostics;
pub mod error;
pub mod expression;
pub mod function;
pub mod language;
pub mod lexer;
pub mod limits;
pub mod node;
pub mod ops;
pub mod parser;
pub mod policy;
pub mod prepared;
pub mod providers;
pub mod schema;
pub mod serialized;
pub mod span;
pub mod token;
pub mod validate;
pub mod value;
pub mod visitor;

mod evaluate;
mod js;
mod jsops;
mod pcre;
mod signatures;
mod strictops;

pub use analysis::Analysis;
pub use cache::{ArrayCache, ExpressionCache};
pub use compiled::{CompiledExpression, CompiledExpressionLanguage, CompiledExpressions};
pub use compiler::Compiler;
pub use constant::{ConstClass, ConstantFunctionProvider, Constants, EnumCase};
pub use deprecation::DeprecationHandler;
pub use diagnostics::{Diagnostic, Severity};
pub use error::{Error, Result};
pub use expression::{Expression, ExpressionSource, ParsedExpression};
pub use function::{
    Dialect, ExpressionFunction, ExpressionFunctionProvider, FunctionSignature, Functions,
    Parameter,
};
pub use language::{ExpressionLanguage, ExpressionLanguageBuilder};
pub use lexer::Lexer;
pub use limits::{
    Budget, CancellationToken, EvalContext, ExecutionLimits, ExecutionReport, LimitExceeded,
    LimitKind,
};
pub use node::{ArrayNode, ConstantNode, GetAttrNode, GetAttrType, Node};
pub use parser::{Name, Parser, IGNORE_UNKNOWN_FUNCTIONS, IGNORE_UNKNOWN_VARIABLES};
pub use policy::{AccessKind, AccessPolicy};
pub use prepared::PreparedExpression;
pub use schema::{Schema, Type};
pub use serialized::SerializedParsedExpression;
pub use span::{Span, SpanMap};
pub use token::{Token, TokenStream, TokenType, TokenValue};
pub use value::{Array, DynObject, Key, Object, Value, Values};
pub use visitor::{Flow, NodeContext, Visitor};

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;

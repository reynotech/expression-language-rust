# Compiled expressions

Runnable version: [`examples/compiled.rs`](../examples/compiled.rs).

## `compile()` emits source for another runtime

`compile()` translates an expression to PHP (as Symfony does) or, in `Dialect::Js`, to the format of the
TypeScript package. **Rust does not execute it**, and compiling is not an optimisation of evaluation.

```rust
use expression_language::{Dialect, ExpressionLanguage, Name};

let names = [Name::new("a"), Name::new("b")];
let php = ExpressionLanguage::new();
assert_eq!(php.compile("a + b", &names)?, "($a + $b)");

let js = ExpressionLanguage::with_dialect(Dialect::Js);
assert_eq!(js.compile("a + b", &names)?, "(a + b)");
// the JS output keeps the TypeScript package's conventions
assert_eq!(js.compile("a ~ b", &names)?, "(a . b)");
assert_eq!(js.compile("a in b", &names)?, "inArray(a, b)");
# Ok::<(), expression_language::Error>(())
```

The `Js` output mirrors the TypeScript package verbatim and is **not guaranteed to be runnable JavaScript**:
`~` is written as `.`, and `**`, `..`, `in`, `not in`, `contains`, `starts with` and `ends with` become calls
(`pow`, `range`, `inArray`, `notInArray`, `strContains`, `strStartsWith`, `strEndsWith`) that the target
environment must define. `Dialect::Strict` has no compiled form.

`Name::aliased("this", "container")` lets the expression say `container` and compiles it to `$this`.

Compiled output built from untrusted expressions is code: never execute it without a sandbox.

## `CompiledExpressionLanguage`

The counterpart of Symfony's class: pre-register expressions once, then evaluate them without lexing, parsing or
a cache lookup. The precompiled data lives in memory; `php_code()` and `dump_compiled()` generate the PHP file
Symfony would. That file is PHP whatever the dialect of the instance (in a `Js` instance the stored trees are
still evaluated with JavaScript semantics), and `Strict` expressions are never precompiled.

```rust
use expression_language::{CompiledExpressionLanguage, ExpressionLanguage, Value, Values};

let compiled = CompiledExpressionLanguage::new(ExpressionLanguage::new()).precompile(["a + 1"]);
assert_eq!(compiled.len(), 1);

let el = CompiledExpressionLanguage::with_compiled(ExpressionLanguage::new(), compiled);
let values = Values::from_iter([("a".to_owned(), Value::Int(2))]);
assert_eq!(el.evaluate("a + 1", &values)?, Value::Int(3));
# Ok::<(), expression_language::Error>(())
```

For running one expression over many records, [`prepare`](guide-prepared.md) is usually the simpler choice.
A function whose PHP compiler can fail is declared with `ExpressionFunction::new_fallible`.

# Security policy

## Reporting a vulnerability

Please report security issues privately through GitHub's
[security advisories](https://github.com/reynotech/expression-language-rust/security/advisories/new)
for this repository. Do not open a public issue. We aim to acknowledge reports within 3 working days.

## What the engine protects, and what it does not

Expressions are a small language, but evaluating **untrusted** expressions is a security decision. Keep these
layers apart:

| Layer | What it is | Provided by |
|---|---|---|
| Evaluator safety | No `unsafe`, no `eval`, no I/O from the language itself; nesting is bounded; `matches` uses the linear-time `regex` crate (no catastrophic backtracking). | The core |
| Resource limits | Bounds on expression size, AST depth, operations, array/string/range sizes, regex size, cumulative value size, plus cancellation. | `ExecutionLimits` (see `AUDIT.md`, finding H2) |
| Access policy | Which functions, constants, properties and methods an expression may reach. | `AccessPolicy` |
| Host extensions | Functions, `Object` implementations and providers **you** register. | You |

**Custom functions, methods and `Object` implementations are not sandboxed.** The engine calls them and can only
bound how often (operation/call budgets) and give them cancellation points; their cost, side effects and the
data they expose are your responsibility. Do not register functions that perform I/O or expose secrets unless
the expression author is trusted.

## Recommendations for untrusted input

1. Use the restrictive limits profile instead of the default (the default preserves Symfony-compatible behaviour
   and is intentionally permissive).
2. Allow-list the functions, properties and methods expressions may use.
3. Cache parsed expressions only through the crate's namespaced cache keys (never build keys yourself).
4. Treat `compile()` output as data: it is source code for another runtime; never execute compiled output built
   from untrusted expressions without a sandbox.
5. Set a deadline or cancellation token for evaluation of user rules.

## Supported versions

Only the latest published minor version receives security fixes while the crate is `0.x`.

# `Dialect::Strict`: specification

Status: **implemented** (branch `p0-hardening`; unreleased, see the `CHANGELOG`). Value rules: `src/strictops.rs`
(one dispatch point in `src/evaluate.rs`); parse-time checks S5.1-S5.3: `src/parser.rs`; registration of the built-ins:
`ExpressionLanguage::{with_dialect, set_dialect, builder}` in `src/language.rs`; vectors and properties: `tests/strict.rs`.
All 626 vectors pass. Every recommendation of section 23 was accepted and implemented (see "Resolution of the open
questions" there). It specifies a third dialect for the `expression-language` crate, next to `Dialect::Php`
(Symfony semantics) and `Dialect::Js` (the TypeScript port). `Php` and `Js` are not touched by anything below; every rule
is about `Strict` only (the differential suites, the fixtures and the benchmarks of those dialects run unchanged).

Machine-readable companion: [`strict-vectors.json`](strict-vectors.json) (626 normative test vectors, run by
`tests/strict.rs`). Where this text and the vectors disagree, that is a bug in one of them: report it, do not pick a
winner silently. (Implementation review: no vector contradicts the text; the one inconsistency of the text itself is
noted at the end of section 8.3.)

Contents: [1 Goals](#1-goals-and-principles) · [2 Conventions](#2-conventions) ·
[3 PHP / JS / Strict table](#3-what-changes-php-js-strict) · [4 Value model](#4-value-model) ·
[5 Syntax](#5-syntax) · [6 Conditions](#6-conditions-and-logical-operators) · [7 Absence](#7-absence-and-null-safe-access) ·
[8 Equality](#8-equality) · [9 Ordering](#9-ordering) · [10 Arithmetic](#10-arithmetic) ·
[11 Strings](#11-strings-and-conversions) · [12 Bitwise](#12-bitwise-operators) · [13 Collections](#13-collections) ·
[14 Objects](#14-objects-and-variables) · [15 Built-ins](#15-built-in-functions) · [16 Errors](#16-error-catalogue) ·
[17 Order of evaluation](#17-order-of-evaluation) · [18 Compile, dump](#18-compilation-dump-and-serialization) ·
[19 Integration](#19-interaction-with-the-existing-machinery) · [20 Implementation notes](#20-implementation-notes-non-normative) ·
[21 Test plan](#21-test-plan) · [22 Migration](#22-migration-and-compatibility) · [23 Open questions](#23-open-questions)

---

## 1. Goals and principles

`Strict` is a dialect for **business rules**: expressions written by people, stored in a database, evaluated against
records, where a wrong answer is worse than an error. Both existing dialects inherit the coercions of their host
language (`'5' + 3` is `8` or `"53"`, `0 == false`, `'0'` is falsy in PHP and truthy in JS, a missing key is `null`,
`1 / 0` depends on the dialect). Those coercions are the usual source of rules that "work" in testing and misfire on
real data.

Principles, in priority order. Every normative rule below follows from them; a rule that does not is a bug.

1. **No implicit conversion between kinds.** The only widening is `int` to `float`, and only where stated
   (arithmetic, ordering, equality). Nothing converts to or from a string, boolean or `null` by itself.
2. **A wrong kind is an error, never a silent result.** The exceptions (`==`/`!=`, `in`, `??`, `?.`) are total
   by design and are listed in one place each.
3. **The result kind depends on the operand kinds, not on their values** (type stability). `6 / 2` is `3.0`
   because `7 / 2` is `3.5`.
4. **No silent overflow, no `NaN`, no `Infinity`.** Integer overflow, float overflow and invalid float results are errors.
5. **Absence is explicit.** `null` is a value that means "nothing here"; `??` and `?.` are the only ways to
   look through it. A missing variable, key or property is an error, not `null`.
6. **Deterministic and portable.** Results do not depend on locale, platform, `precision` settings or the host
   language. Strings compare by code point.
7. **Reuse before invention.** Same lexer, parser, precedence, `Error` variants, message shapes, limits, policy,
   cache and analysis machinery as the other dialects; new code is confined to the value operations.

Non-goals: being a superset or a subset of `Php` (it is neither: it rejects most of what coerces, and rejects a few
things `Php` accepts that do not coerce, such as `?:`), producing PHP or JS source (section 18), sandboxing
host functions (unchanged from the other dialects), static typing (that is `validate`, section 19.4).

## 2. Conventions

* MUST, MUST NOT, SHOULD, MAY as in RFC 2119.
* *Kind* is the variant of `Value`: `null`, `bool`, `int`, `float`, `string`, `array`, `object`. The *type name* used in
  messages is `Value::type_name()`: `null`, `bool`, `int`, `float`, `string`, `array` (lists and hashes alike) or
  the class name of an object (`Object::class_name()`).
* *Number* means `int` or `float`. *Finite float* means not `NaN` and not infinite.
* Errors are the crate's `Error` variants; the "kind" printed by `Error::kind()` is quoted for readability:
  `Type` = `TypeError`, `DivisionByZero` = `DivisionByZeroError`, `Runtime` = `RuntimeException`,
  `Arithmetic` = `ArithmeticError`, `Value` = `ValueError`, `Syntax` = `SyntaxError`, `Logic` = `LogicException`.
  `Limit`, `Cancelled` and `AccessDenied` are unchanged and take precedence as in the other dialects.
* Messages are given as templates; section 16 is the single catalogue. `{L}`/`{R}`/`{T}` are type names, `{op}` is
  the operator token **as written** (`&&` stays `&&`, `starts with` has one space), integers are decimal, floats are
  rendered with `ops::float_repr` (`1.0`, `0.5`, `1.0E+25`, `-0.0`, `NAN`, `INF`, `-INF`).
* Examples are `expression => result`. `Err(Type)` means `Error::Type` with the catalogue message. Floats are written
  with a decimal point (`3.0`) to show that the kind is `float`.
* Statements about `Php`/`Js` results were checked by running the crate in those dialects (which are differentially
  tested against Symfony on PHP 8.5 and against Node.js), and the PHP and JavaScript operator cells of section 3
  were also run with PHP 8.5.0 and Node 24 directly.

## 3. What changes: PHP, JS, Strict

The table is the quickest way to see the dialect. Each row has a vector in group `tbl` (`strict-vectors.json`), so the
Strict column is tested, and the PHP and JS columns are the actual output of the crate's `Php` and `Js` dialects.

| # | Expression | PHP (`Dialect::Php`) | JS (`Dialect::Js`) | Strict | Vector |
|---|---|---|---|---|---|
| 1 | `'5' + 3` | `8` | `'53'` | `Err(Type)` | `tbl-001` |
| 2 | `'abc' + 1` | `Err(Type)` | `'abc1'` | `Err(Type)` | `tbl-002` |
| 3 | `'5' * '4'` | `20` | `20` | `Err(Type)` | `tbl-003` |
| 4 | `'1.5' + 1` | `2.5` | `'1.51'` | `Err(Type)` | `tbl-004` |
| 5 | `null + 1` | `1` | `1` | `Err(Type)` | `tbl-005` |
| 6 | `true + true` | `2` | `2` | `Err(Type)` | `tbl-006` |
| 7 | `[1] + [2]` | `[1]` | `'12'` | `Err(Type)` | `tbl-007` |
| 8 | `-'5'` | `-5` | `-5` | `Err(Type)` | `tbl-008` |
| 9 | `0 == false` | `true` | `true` | `false` | `tbl-009` |
| 10 | `'1' == 1` | `true` | `true` | `false` | `tbl-010` |
| 11 | `0 == ''` | `false` | `true` | `false` | `tbl-011` |
| 12 | `null == 0` | `true` | `false` | `false` | `tbl-012` |
| 13 | `null == false` | `true` | `false` | `false` | `tbl-013` |
| 14 | `'1e3' == '1000'` | `true` | `false` | `false` | `tbl-014` |
| 15 | `[1, 2] == [1, 2]` | `true` | `false` | `true` | `tbl-015` |
| 16 | `1 === 1.0` | `false` | `true` | `true` | `tbl-016` |
| 17 | `1 in ['1']` | `false` | `false` | `false` | `tbl-017` |
| 18 | `'0' ? 'y' : 'n'` | `'n'` | `'y'` | `Err(Type)` | `tbl-018` |
| 19 | `[] ? 'y' : 'n'` | `'n'` | `'y'` | `Err(Type)` | `tbl-019` |
| 20 | `0 ? 'y' : 'n'` | `'n'` | `'n'` | `Err(Type)` | `tbl-020` |
| 21 | `!'a'` | `false` | `false` | `Err(Type)` | `tbl-021` |
| 22 | `true and 'x'` | `true` | `'x'` | `Err(Type)` | `tbl-022` |
| 23 | `a ?: 'b'` with `a` = `'x'` | `'x'` | `'x'` | `Err(Syntax)` | `tbl-023` |
| 24 | `x ?? 2` with `x` = `null` | `2` | `2` | `2` | `tbl-024` |
| 25 | `1 / 0` | `Err(DivisionByZero)` | `Err(DivisionByZero)` | `Err(DivisionByZero)` | `tbl-025` |
| 26 | `5 % 0` | `Err(DivisionByZero)` | `Err(DivisionByZero)` | `Err(DivisionByZero)` | `tbl-026` |
| 27 | `7 / 2` | `3.5` | `3.5` | `3.5` | `tbl-027` |
| 28 | `6 / 2` | `3` | `3` | `3.0` | `tbl-028` |
| 29 | `9223372036854775807 + 1` | `9.223372036854776E+18` | `9.223372036854776E+18` | `Err(Arithmetic)` | `tbl-029` |
| 30 | `2 ** 63` | `9.223372036854776E+18` | `9.223372036854776E+18` | `Err(Arithmetic)` | `tbl-030` |
| 31 | `2 ** -1` | `0.5` | `0.5` | `Err(Arithmetic)` | `tbl-031` |
| 32 | `5 % 2.5` | `1` | `0` | `Err(Type)` | `tbl-032` |
| 33 | `'a' ~ 1` | `'a1'` | `'a1'` | `Err(Type)` | `tbl-033` |
| 34 | `true ~ 'x'` | `'1x'` | `'truex'` | `Err(Type)` | `tbl-034` |
| 35 | `null ~ 'x'` | `'x'` | `'nullx'` | `Err(Type)` | `tbl-035` |
| 36 | `'10' < '9'` | `false` | `true` | `true` | `tbl-036` |
| 37 | `'abc' < 5` | `false` | `false` | `Err(Type)` | `tbl-037` |
| 38 | `1 < '2'` | `true` | `true` | `Err(Type)` | `tbl-038` |
| 39 | `null < 1` | `true` | `true` | `Err(Type)` | `tbl-039` |
| 40 | `5 & '3'` | `1` | `1` | `Err(Type)` | `tbl-040` |
| 41 | `'a' \| 'b'` | `'c'` | `0` | `Err(Type)` | `tbl-041` |
| 42 | `1 << 64` | `0` | `1` | `Err(Arithmetic)` | `tbl-042` |
| 43 | `1 << -1` | `Err(Arithmetic)` | `-2147483648` | `Err(Arithmetic)` | `tbl-043` |
| 44 | `1 matches '/1/'` | `1` | `true` | `Err(Type)` | `tbl-044` |
| 45 | `'abc' matches '/b/'` | `1` | `true` | `true` | `tbl-045` |
| 46 | `123 contains 2` | `true` | `true` | `Err(Type)` | `tbl-046` |
| 47 | `'a'..'c'` | `['a', 'b', 'c']` | `['a', 'b', 'c']` | `Err(Type)` | `tbl-047` |
| 48 | `3..1` | `[3, 2, 1]` | `[3, 2, 1]` | `[]` | `tbl-048` |
| 49 | `a['k']` with `a` = `{j: 1}` | `null` | `null` | `Err(Runtime)` | `tbl-049` |
| 50 | `u.nope` with `u` a `User` object that has no `nope` | `null` | `null` | `Err(Runtime)` | `tbl-050` |
| 51 | `a.b` with `a` = `[1]` | `Err(Runtime)` | `null` | `Err(Runtime)` | `tbl-051` |
| 52 | `n.name` with `n` = `null` | `Err(Runtime)` | `Err(Runtime)` | `Err(Runtime)` | `tbl-052` |
| 53 | `n?.name` with `n` = `null` | `null` | `null` | `null` | `tbl-053` |
| 54 | `max(1, '2')` | `'2'` | `2` | `Err(Type)` | `tbl-054` |
| 55 | `1e999` | `INF` | `INF` | `Err(Syntax)` | `tbl-055` |
| 56 | `9223372036854775808` | `9.223372036854776E+18` | `9.223372036854776E+18` | `Err(Syntax)` | `tbl-056` |
| 57 | `-9223372036854775807 - 1` | `-9223372036854775808` | `-9.223372036854776E+18` | `-9223372036854775808` | `tbl-057` |
| 58 | `0.1 + 0.2 == 0.3` | `false` | `false` | `false` | `tbl-058` |


Reading notes.

* **PHP** column: `Dialect::Php`, which is Symfony. `matches` returns the integer `1`/`0` there (it is `preg_match`),
  not a boolean. The float `9.223372036854776E+18` is `(float) 2**63` as PHP prints it.
* **JS** column: `Dialect::Js`, which follows the TypeScript port, not raw JavaScript. Two places where they differ
  and that matter here: the TS port rejects an exact-zero divisor, so `1 / 0` and `5 % 0` are `DivisionByZero` in
  `Dialect::Js` (raw JavaScript on Node gives `Infinity` and `NaN`); and `Dialect::Js` keeps JS numbers
  in `int` when integral and within 2^53 (so `-9223372036854775807 - 1` is a float there). The coercions
  themselves (`'5' + 3` is `"53"`, `'0'` truthy, `1 << 64` is `1`, `5 % 2.5` is `0`) are identical to Node.
* Row 16: `===` is an exact alias of `==` in Strict (section 8.4). In `Php` it is the identity operator
  and differs from `==`; code that relies on `1 === 1.0` being `false` must be rewritten, not just re-run.
* Rows 9 to 14 are the "`==` is false, not an error" decision; section 8.2 justifies it.
* The issue-level examples: `'5' + 3` (row 1), `0 == false` (row 9), `'0'` as a condition (row 18), `1 / 0` (row 25).

## 4. Value model

### 4.1 Kinds

`Strict` evaluates over the existing `Value` enum, unchanged: `Null`, `Bool`, `Int(i64)`, `Float(f64)`,
`String` (UTF-8), `Array` (ordered map with `Key::Int`/`Key::Str`; lists and hashes are the same kind), `Object`
(host `Arc<dyn Object>`). No kind is added and no `Value` method changes. What changes is how operators treat them.

* **S4.1.1** An `int` is a 64-bit signed integer. Arithmetic on two ints is *checked*: overflow is
  `Err(Arithmetic)`, never a float (section 10.2).
* **S4.1.2** A `float` produced by Strict evaluation is always finite. Operations that would produce `NaN` or an
  infinity are `Err(Arithmetic)` (section 10.5). `-0.0` is a valid float; `-0.0 == 0.0` is `true` (section 8.1).
* **S4.1.3** `null` is a value of its own. It is not `0`, `''`, `false` or `[]`; arithmetic, concatenation, ordering,
  bitwise operators and conditions on it are errors; it is `==` only to itself (section 8).
* **S4.1.4** A `string` is never numeric. No operator, function or comparison reinterprets `'5'`, `'1e3'` or `' 7 '`
  as a number. Explicit conversion is `int()` / `float()` (section 11.3).
* **S4.1.5** `bool` is its own kind. It is not an integer (`true + 1` is `Err(Type)`) and not a string.
* **S4.1.6** Lists and hashes are one kind, `array`. A list is an array whose keys are `0..n-1` in order; no operator
  depends on the difference except where stated for keys (section 13.1).
* **S4.1.7** Objects are opaque host values. Strict never converts them (`__toString` is ignored; `~` and `str()`
  reject them).

### 4.2 Non-finite floats from the host

An expression cannot create `NaN` or an infinity, but the host can put one in the variables. To keep the check
O(1), Strict does not scan values on entry; instead:

* **S4.2.1** Reading a variable, `??`, `?.`, ternary branches and array/hash construction never inspect floats.
* **S4.2.2** Every operator or built-in that *consumes* a float as a number operand (arithmetic, unary `-`/`+`,
  ordering, `**`, `min`/`max`, `str`, `int`, `float`, `floor`, `ceil`, `round`) MUST reject a non-finite one with
  `Err(Value)` "Float operand must be finite, {repr} given", after the operand kinds have been checked.
* **S4.2.3** `==`/`!=` is total and follows IEEE 754 (`NaN != NaN`, `INF == INF`); it never errors.

### 4.3 Widening

`int` to `float` is the only conversion the engine performs. It is `i as f64` (round to nearest, ties to even),
which is exact for |n| <= 2^53 and rounds beyond. It happens:

* in `+ - * / **` when exactly one operand is a float (section 10);
* in `<`, `>`, `<=`, `>=`, `==`, `!=`, `in` between an int and a float, **but there it is exact, not an `as f64`
  conversion** (section 8.1): `9007199254740993 == 9007199254740992.0` is `false`.

`9007199254740993 + 0.0 => 9007199254740992.0` (lossy, documented, deterministic). Rules that must stay exact use ints.

## 5. Syntax

`Strict` uses the **`Php` lexer and parser**: same tokens, byte-offset cursors (positions in errors are
`offset + 1`, as in Symfony), same precedence and associativity table, `/* */` comments, `1_000` separators, `.5`,
`1e3`, `TRUE`/`FALSE`/`NULL`, `[...]`, `{...}`, `a?.b`, `a ?? b`, `not`/`!`, `and`/`&&`, `or`/`||`, `xor`,
`===`/`!==`, `matches`, `contains`, `starts with`, `ends with`, `in`, `not in`, `..`. Implementations MUST NOT fork the
lexer or parser: they add `Dialect::Strict` to the places that today say `Dialect::Php` (section 20) and add the three
checks below. Changing a precedence or adding an operator is out of scope.

Differences, all reported as `Err(Syntax)` through `Error::syntax` (so the message ends with
`around position N for expression `...`.`):

* **S5.1 `?:` is not available.** The elvis form `a ?: b` (a `Conditional` with no middle expression) is rejected at
  parse time: `The "?:" operator is not available in the Strict dialect`. The position is that of the `?` token.
  Rationale: its only useful meaning in PHP (`name ?: 'anon'`) is the truthiness coercion Strict forbids, and with
  a boolean left side it is just `or`. The full form `a ? b : c` and the short form `a ? b` (null when false) stay.
  A tree built some other way (deserialized, `Node` API) that still contains an elvis node is evaluated by the
  rules of section 6.3, so evaluation is total.
* **S5.2 Integer literals must fit in an `int`.** `9223372036854775808` is
  `The integer literal "9223372036854775808" is out of the 64-bit range` (the other dialects silently make it a
  float). The one exception is the literal `9223372036854775808` that is the **direct operand of a unary `-`**: the
  parser folds the pair into `Constant(Int(i64::MIN))`, so `-9223372036854775808` is the smallest integer and
  `dump()` of it round-trips. `-(9223372036854775808)` is an error (parentheses make it a different operand).
* **S5.3 Float literals must be finite.** `1e999` is `The float literal "1e999" is out of range`. (Literals such as
  `1e3`, `2e-3`, `.5` stay valid floats; `1e3` is `1000.0`, never an int.)

Nothing else is rejected at parse time. In particular `===`, `!==`, `xor`, `not in`, string escapes and
the `IGNORE_UNKNOWN_*` flags work as in `Php`. Postfix `[...]`/`.name` on a string literal is a syntax error in all
dialects (parser behaviour, unchanged).

## 6. Conditions and logical operators

### 6.1 Rule

* **S6.1.1** `not`/`!`, `and`/`&&`, `or`/`||`, `xor` and the condition of `? :` require a `bool`. Anything else is
  `Err(Type)` "Operator "{op}" expects a bool operand, {T} given", where `{op}` is `not`, `!`, `and`, `&&`, `or`, `||`,
  `xor` or `?` (the ternary condition, for both the full and the short form).
* **S6.1.2** There is no truthiness: `0`, `0.0`, `''`, `'0'`, `[]`, `null`, objects are *errors* in a condition, not
  false, and non-zero numbers, non-empty strings, non-empty arrays are errors, not true.
* **S6.1.3** The result of `not`, `!`, `and`, `or`, `xor` is always a `bool` (never one of the operands, unlike `Js`).

```
!x            x = '0'    => Err(Type)  Operator "!" expects a bool operand, string given
1 and true               => Err(Type)  Operator "and" expects a bool operand, int given
x ? 'y' : 'n' x = null   => Err(Type)  Operator "?" expects a bool operand, null given
(x ?? false) ? 1 : 2  x = null => 2    // the explicit way to read a nullable flag
```

### 6.2 Short-circuit

`and`/`&&` evaluates the right operand only if the left is `true`; `or`/`||` only if the left is `false`; `xor`
evaluates both. The right operand is checked for kind **only when it is evaluated**: `false and 'a'` is `false`,
`true or 1` is `true`, but `true and 'a'` is `Err(Type)`. (Statically, `validate` reports the unreachable operand,
section 19.4; at run time the dynamic rule is the definition.)

### 6.3 Elvis in trees that did not come from the parser

For a `Conditional` node without a middle expression (only reachable through `evaluate_nodes`, deserialization or
the `Node` API): the left value MUST be a `bool` (else `Err(Type)` with `{op}` = `?:`); if `true` it is the result;
if `false` the third expression is the result. This is `a or b` with `b` of any kind. The parser never produces it
(S5.1).

## 7. Absence and null-safe access

`null` means "no value". Everything else that is missing is an error unless the expression says otherwise.

### 7.1 `??`

* **S7.1.1** `a ?? b` evaluates `a`; if the result is `null` the result is `b` (evaluated now, not before),
  otherwise the result is `a`. Only `null` counts: `0 ?? 1` is `0`, `'' ?? 1` is `''`, `false ?? 1` is `false`.
  Chains associate to the right as in `Php`: `x ?? y ?? 3`.
* **S7.1.2** *Absence inside the left operand.* When the left operand is a variable or an access chain (`a`, `a.b`,
  `a['k']`, `a.b[0].c`, the chains the parser marks with `is_null_coalesce`), these conditions, and only these, count
  as `null` instead of raising:
  1. the variable is not defined (declared in `prepare`, or `NullCoalescedName`) -> `null`;
  2. a link in the chain has a `null` receiver (`a` is `null` in `a.b`, `a.b` is `null` in `a.b.c`);
  3. the object has no such property (`Object::get_property` returned `None`);
  4. the array has no such key / the index is out of range.
* **S7.1.3** *A wrong kind is not absence.* `i.x ?? 'd'` with `i = 1`, `s[0] ?? 'd'` with `s = 'abc'`, `x[0] ?? 'd'`
  with `x = 5` are still `Err(Runtime)` ("non-object" / "non-array"). `Php` returns `'d'` or even `'a'` there; Strict
  never indexes strings and never treats an `int` as an empty container.
* **S7.1.4** A method call is not absence: `n.greet() ?? 'x'` with `n = null` is `Err(Runtime)`
  ("non-object"); write `n?.greet() ?? 'x'`.
* **S7.1.5** Errors raised *inside* the left operand that are not one of the four conditions (a function throws, a
  division by zero, `1 + 'a'`) propagate.

### 7.2 `?.`

* **S7.2.1** `a?.b`, `a?.b()`, `a?.[k]`: if `a` is `null` the result is `null` and **the rest of the chain is skipped**
  (`n?.a.b.c` is `null`, as in `Php`). `?.` guards a `null` receiver and nothing else: `u?.missing` with a non-null
  object that has no `missing` is still `Err(Runtime)` (unknown property), and `x?.y` with `x` undefined is
  `Err(Runtime)` (undefined variable).
* **S7.2.2** `??` and `?.` compose: `n?.name ?? 'x'` is `'x'` when `n` is `null` or `n.name` is `null`.

### 7.3 Undefined variables

* **S7.3.1** In `evaluate()` the variable names are the keys of the values map, so an unknown variable is a parse
  error as in `Php` (`Variable "a" is not valid ...`). With `prepare()`, `IGNORE_UNKNOWN_VARIABLES` or a `declare`d name that is missing from the
  values, the variable is *undefined*, and **Strict distinguishes undefined from `null`** (the `Values` map can):
  reading it is `Err(Runtime)` "Undefined variable "{name}".". `Php` reads it as `null`.
* **S7.3.2** The only exceptions are the left operand of `??` (S7.1.2). A variable that is present with value `null`
  is `null`.
* **S7.3.3** `evaluate_many` reports the error per record, as for any error.

## 8. Equality

### 8.1 Definition

`==`/`!=` (and `===`/`!==`, S8.4) are **total**: they never raise a kind error. `a == b` is `true` iff:

| kinds of (a, b) | equal when |
|---|---|
| `null`, `null` | always |
| `bool`, `bool` | same value |
| `int`, `int` | same value |
| `float`, `float` | IEEE `==` (`0.0 == -0.0`; `NaN != NaN`) |
| `int`, `float` (either order) | the float is finite, integral, within the `i64` range, and equals the int **exactly** |
| `string`, `string` | same sequence of code points (byte-equal UTF-8). Case-sensitive, no normalisation |
| `array`, `array` | same number of entries, and for every key of `a` the same key (`Key::Int` vs `Key::Str` are different keys) exists in `b` with an equal value (recursively, this table). **Key order is ignored** |
| `object`, `object` | the same object (`Arc::ptr_eq`) |
| any other pair | `false` |

`!=` is the negation. `[1] == [1.0]` is `true`; `1 == 1.0` is `true`; `9007199254740993 == 9007199254740992.0` is
`false` (exact; no rounding through `f64`, which also keeps `==` transitive); `{1: 'a'} == {'1': 'a'}` is `false`.

### 8.2 Why `false`, not an error, for different kinds

The alternatives were: (a) `Err(Type)` for any cross-kind comparison, (b) `false`. Both satisfy "no coercion". (b) is
chosen because:

1. `x == null` is the most common absence test in a rule; (a) would have to special-case `null`, and a second special
   case follows (`== true` on a nullable flag), so the rule stops being "equality is total".
2. `in`, array equality and `min`/`max` over heterogeneous data would otherwise raise or not depending on the
   *order* of the elements, which is data-dependent and hard to test. (b) makes all of them order-independent.
3. It matches `Php`'s `===` (plus int/float widening), the only equality a business rule can reason about, and the
   `0 == false` => `false` expectation of the original issue.
4. The price, a silent `false` for `status == 1` when `status` is `'1'`, is real. It is paid back statically:
   `validate` flags a comparison whose operand types can never be equal (`EL008`, section 19.4), and the vectors keep
   the behaviour visible. Open question Q1 records the alternative.

### 8.3 `in` / `not in`

`needle in haystack`: `haystack` MUST be an `array` (else `Err(Type)`
`in_array(): Argument #2 ($haystack) must be of type array, {T} given`; strings are not haystacks, use `contains`).
The result is `true` iff some **value** of the array is `==` to the needle by S8.1. Keys are never searched.
Mixed-kind arrays are fine and never raise: `1 in ['a', 2, 1]` is `true`. `1 in [1.0]` is `true`
(`Php`: `false`, because its `in` is `in_array(..., true)`). `not in` is the negation.

Note on the text: principle 2 in section 1 lists `in` among the operators that are "total by design". It is total over
the *needle and the elements* (any kinds, never an error); the *haystack* must be an array, as stated above and as the
vectors `coll-061`..`coll-064` fix. The implementation follows this section and the vectors. `x in a..b` (a range, a
run of integers) is answered without building the range, with the same charges, limits and errors.

### 8.4 `===` and `!==`

They are **exact aliases** of `==` and `!=`: same node semantics, same result, `dump()` keeps what was written. Dropping
them would need a lexer change and would make rules ported from `Php` fail to parse instead of failing to
compile-check; keeping them as aliases costs nothing. Consequence to document loudly: `1 === 1.0` is `true` in Strict
and `false` in `Php`. Open question Q2.

## 9. Ordering

`<`, `>`, `<=`, `>=`:

* **S9.1** Both operands numbers: compared exactly (int/int by value; float/float by value; int/float by the exact
  algorithm below, never through an `as f64` of the int). Result `bool`.
* **S9.2** Both operands strings: compared by **Unicode code point**, which is exactly the bytewise order of the UTF-8
  encoding. No locale, no case folding, no numeric strings: `'10' < '9'` is `true`, `'B' < 'a'` is `true`,
  `'é' > 'z'` is `true`, and `'😀' > '～'` is `true` (`Js` compares UTF-16 code units and says `false`).
* **S9.3** Anything else, including `bool`, `null`, arrays, objects and mixed kinds, is `Err(Type)`
  "Unsupported operand types: {L} {op} {R}". There is no chaining and no `<=>`.
* **S9.4** A non-finite float operand is `Err(Value)` (S4.2.2).

```
fn cmp_int_float(i: i64, f: f64) -> Ordering {      // f is finite
    if f >= 9223372036854775808.0 { return Less }
    if f <  -9223372036854775808.0 { return Greater }
    let t = f.trunc();                              // exactly representable as i64
    match i.cmp(&(t as i64)) {
        Equal => 0.0f64.partial_cmp(&(f - t)).unwrap(),   // the fraction decides
        o => o,
    }
}
```

## 10. Arithmetic

### 10.1 Kinds

| operator | operands | result |
|---|---|---|
| `+` `-` `*` | `int`, `int` | `int` (checked) |
| `+` `-` `*` | `float` with `int` or `float` | `float` |
| `/` | any two numbers | `float` (always) |
| `%` | `int`, `int` | `int` |
| `**` | `int`, `int >= 0` | `int` (checked) |
| `**` | `int`, `int < 0` | `Err(Arithmetic)` |
| `**` | `float` with a number | `float` |
| unary `-` | `int` / `float` | same kind (checked) |
| unary `+` | `int` / `float` | the operand |

Every other kind pair is `Err(Type)` "Unsupported operand types: {L} {op} {R}" (unary: "Unsupported operand type for
unary "{op}": {T}"). That includes strings (even numeric ones), `bool`, `null`, arrays (**no array union with `+`**) and
objects. Mixed int/float uses widening (4.3).

### 10.2 Overflow

Integer `+ - *`, `**` and unary `-` are checked (`i64::checked_*`). On overflow: `Err(Arithmetic)`
"Integer overflow: {l} {op} {r}" (unary: "Integer overflow: -({l})").

```
9223372036854775807 + 1        => Err(Arithmetic)  Integer overflow: 9223372036854775807 + 1
-(-9223372036854775807 - 1)    => Err(Arithmetic)  Integer overflow: -(-9223372036854775808)
2 ** 63                        => Err(Arithmetic)  Integer overflow: 2 ** 63
(-2) ** 63                     => -9223372036854775808
3037000499 * 3037000499        => 9223372030926249001
```

There is never a silent promotion to `float`. A rule that wants floats says so: `price * 1.0`.

### 10.3 Division and modulo

* **S10.3.1** `/` converts both operands to `float` (4.3) and divides. The divisor is checked **after** the operand
  kinds: a divisor equal to `0` or `0.0` or `-0.0` is `Err(DivisionByZero)` "Division by zero." (so `'a' / 0` is
  `Err(Type)`, `1 / 0` and `1 / 0.0` are `Err(DivisionByZero)`).
* **S10.3.2** Integer division is the function `intdiv(a, b)` (both `int`): truncates toward zero;
  `b == 0` is `Err(DivisionByZero)`; `intdiv(i64::MIN, -1)` is `Err(Arithmetic)` "Integer overflow: intdiv(-9223372036854775808, -1)".
  A `div` operator was rejected: it needs a lexer/parser change and a new keyword that can clash with variable names.
* **S10.3.3** `%` takes two `int`s only (`5.0 % 2` is `Err(Type)`; there is no float remainder in v1, see Q12). The result has the sign of the dividend (`-7 % 3` is `-1`, `7 % -3` is `1`). A zero divisor is
  `Err(DivisionByZero)` "Modulo by zero.". `i64::MIN % -1` is `0` (mathematically exact, not an overflow).

`7 / 2 => 3.5`, `6 / 2 => 3.0`, `0 / 5 => 0.0`, `intdiv(7, 2) => 3`, `6 / 2 == 3` is `true` (widening in `==`).
Why `/` is always a float: PHP's "`int` when exact, else `float`" makes the kind of `a / b` depend on the data, which is
exactly the unpredictability Strict removes (principle 3).

### 10.4 Exponent

* `int ** int` with a non-negative exponent is exact and checked (`2 ** 62` is `4611686018427387904`, `0 ** 0` is `1`).
* `int ** int` with a **negative** exponent is `Err(Arithmetic)` "Negative exponent with integer operands: {l} ** {r}"
  (including `0 ** -1`): the result would be a float for some data and an error for others. Write `2.0 ** -1` (`0.5`).
* With a `float` operand: `powf`; the result must be finite (10.5). `2 ** 0.5` is `1.4142135623730951`.
* Precedence quirks of the shared parser (unary minus binds tighter than `**`: `-2 ** 2` is `(-2) ** 2`; `**` is
  right-associative) are unchanged.

### 10.5 Non-finite results

If `+ - * / **` on finite floats produces `NaN` or an infinity, the result is `Err(Arithmetic)`
"Float result is not finite: {l} {op} {r}" (operands as written by `float_repr`/decimal):

```
1e308 * 10            => Err(Arithmetic)  Float result is not finite: 1.0E+308 * 10
(-8) ** (1 / 3)       => Err(Arithmetic)  Float result is not finite: -8 ** 0.3333333333333333
0.0 ** -1             => Err(Arithmetic)  Float result is not finite: 0.0 ** -1
```

Unary `-` on a float cannot overflow; `-0.0` stays `-0.0` (`-0.0 == 0.0` is `true`, `str(-0.0)` is `"-0.0"`).

## 11. Strings and conversions

### 11.1 Concatenation `~`

`~` takes **two strings** and returns a string. Any other kind is `Err(Type)` "Unsupported operand types: {L} ~ {R}":
numbers, `bool`, `null`, arrays and objects are never stringified implicitly. `'a' ~ 1`, `1 ~ 2`, `'a' ~ null`,
`'a' ~ true` are all errors; write `'a' ~ str(1)`. `max_string_length` is checked before the result is built.

### 11.2 Length, contains, starts with, ends with

* `len(s)` (section 15): the number of **Unicode code points** (`str::chars().count()`): `len('héllo')` is `5`,
  `len('😀')` is `1`, a decomposed `é` (`e` + U+0301) is `2`. Not bytes (PHP `strlen`), not UTF-16 units (JS `.length`),
  no normalisation.
* `contains`, `starts with`, `ends with`: both operands strings, case-sensitive, bytewise (equivalently code point)
  substring tests; the empty needle is always found. A non-string operand is `Err(Type)` shaped like PHP's
  `str_contains(): Argument #1 ($haystack) must be of type string, int given` (`str_starts_with`, `str_ends_with`; the
  needle is `Argument #2 ($needle)`; when both are wrong the haystack is reported). `Php` coerces here (`123 contains 2`
  is `true`).

### 11.3 Conversion functions

Explicit conversions are ordinary built-in functions (section 15). They are the *only* way to cross kinds, they are
total on the documented domain and reject everything else (never a silent default).

| call | accepts | result |
|---|---|---|
| `str(v)` | `string` (identity), `int` (decimal), `float`, `bool` (`"true"`/`"false"`) | `string`; `null`, arrays, objects: `Err(Type)` |
| `int(v)` | `int` (identity); `float` that is finite, integral and in range; `string` matching `^[+-]?[0-9]+$` and fitting `i64` | `int`; other floats/strings `Err(Value)`; other kinds `Err(Type)` |
| `float(v)` | `float` (identity); `int`; `string` matching `^[+-]?[0-9]+(\.[0-9]+)?([eE][+-]?[0-9]+)?$` with a finite value | `float`; other strings `Err(Value)`; other kinds `Err(Type)` |

`str(float)` is the **shortest decimal string that round-trips, in plain positional notation (no exponent), with at
least one fractional digit**: `str(1.0)` is `"1.0"`, `str(0.1 + 0.2)` is `"0.30000000000000004"`,
`str(1e21)` is `"1000000000000000000000.0"`, `str(1e-7)` is `"0.0000001"`, `str(-0.0)` is `"-0.0"`. (Rust: `format!("{}", f)`,
plus `.0` when there is no `.`.) It is deliberately not PHP's `precision=14` and not JS's `1e+21`. Diagnostics
(section 16) use `float_repr` instead, so error messages and `str()` can differ for very large or small floats.

`int('007')` is `7`, `int('+7')` is `7`, `int('-0')` is `0`; `int(' 42')`, `int('4.2')`, `int('1e3')`, `int('')`,
`int('0x10')`, `int('1_000')`, `int('9223372036854775808')` are `Err(Value)`; `int(5.5)` and `int(1e19)` are `Err(Value)`;
`int(true)`, `int(null)` are `Err(Type)`. There is no `bool()`: compare (`x == 1`, `x != ''`, `len(x) > 0`).

### 11.4 `matches`

`subject matches pattern`: both operands strings (else `Err(Type)` "Unsupported operand types: {L} matches {R}"; `null`
is **not** an empty subject as in `Php`). The result is a **`bool`** (`Php` returns the int `1`/`0`).
Pattern syntax is the crate's PCRE front end (`pcre.rs`): delimiters (`/.../`), flags `imsxUuA`, the `regex` crate engine, **no
look-around or back-references**, anchors and classes as in `regex`. An invalid pattern is `Err(Syntax)`
"Regexp "{pattern}" passed to "matches" is not valid" followed by the engine's text (the suffix is implementation-defined;
the prefix is normative). Regex limits (`max_regex_pattern_length`, compiled size, cache) apply as today.

## 12. Bitwise operators

* `&`, `|`, `^`, `<<`, `>>`: both operands `int`; anything else (floats, even `3.0`, strings, `bool`) is
  `Err(Type)` "Unsupported operand types: {L} {op} {R}". `Php`'s byte-wise string bit operations do not exist.
* Shift count must be in `0..=63`; otherwise `Err(Arithmetic)` "Bit shift count {n} is out of range 0..63" (negative
  counts, and `>= 64`, which `Php` turns into `0`/`-1` and `Js` wraps modulo 32).
* `<<` is a bit operation: bits shifted out are discarded, no overflow error (`1 << 63` is `-9223372036854775808`);
  `>>` is arithmetic (sign-extending).
* Unary `~`: `int` only (`~5` is `-6`); other kinds `Err(Type)` "Unsupported operand type for unary "~": {T}".

## 13. Collections

### 13.1 Arrays, hashes, keys

* **S13.1.1** `[a, b]` builds keys `Int(0..)`. `{k: v}` keys are: a bare name (a `string`), a string, a number literal (an
  `int`), or a parenthesised expression whose value MUST be an `int` or a `string` (else `Err(Type)`
  "Cannot access offset of type {T} on array"; `null`/`bool`/`float` keys are not converted).
* **S13.1.2** **Keys are never normalised.** `{'12': 'x'}` has the string key `"12"`; `{12: 'x'}` the int key `12`; they
  are different keys, `{1: 'a', '1': 'b'}` has two entries, `{'12': 'x'}[12]` is `Err(Runtime)` "Undefined array key 12.".
  This departs from PHP, where `'12'` becomes `12`. (Host-built arrays go through `Key::from_str`, which does normalise
  decimal strings; see Q5.) Duplicate keys in a literal: the last wins.
* **S13.1.3** An empty list and an empty hash are the same value (`[] == {}`).

### 13.2 Access `a[k]`

* The receiver MUST be an `array` (or an object whose `is_array_access()` is true, section 14.3). Otherwise
  `Err(Runtime)` "Unable to get an item of non-array "{dump}"." where `{dump}` is the receiver's `Node::dump()`. This
  includes `null`, numbers and **strings**: Strict has no string indexing (`s[0]` is an error; there is no replacement
  in the built-ins, see Q11).
* The key MUST be an `int` or a `string`; any other kind is `Err(Type)` "Cannot access offset of type {T} on array"
  (`[1, 2][1.0]`, `[1, 2][true]`, `[1, 2][null]` all fail).
* A key that is not present is `Err(Runtime)` "Undefined array key {key}." with `{key}` the decimal int or the string in
  double quotes (`"` and `\` escaped with a backslash). There is no negative indexing: `a[-1]` is a key like any other,
  so `[10, 20, 30][-1]` is "Undefined array key -1." and an out-of-range list index is the same error.
  `a[k] ?? d` is the explicit way to get `d` (S7.1.2).
* `.name` on an array is `Err(Runtime)` "Unable to get property "name" of non-object "{dump}"."; arrays use `[]` only
  (`Js` allows `a.length`, `a.key`; Strict does not).

### 13.3 `count`, ranges, `min`, `max`

* `count(a)`: exactly one `array` argument; the number of entries. No `COUNT_RECURSIVE`, no `Countable` objects
  (`Err(Type)` otherwise).
* `a..b`: both `int` (else `Err(Type)` "Unsupported operand types: {L} .. {R}"; no float or character ranges, no
  `null`/numeric-string operands). Inclusive on both ends, ascending. **If `a > b` the result is the empty array**
  (not descending: `1..n` with `n = 0` must not become `[1, 0]`; Q4). The length is checked against
  `max_range_length` (and the default 1,000,000 cap) *before* allocation, with the existing `Value`/`Limit` errors.
* `min`/`max`: section 15.

### 13.4 Literals and results

The result of a hash or list literal, `..`, and every array-producing built-in is an `array` of the same kind; no
operator mutates an operand.

## 14. Objects and variables

### 14.1 Property access

* **S14.1.1** `o.name`: `o` MUST be an object. A non-object (including `null`, arrays, numbers) is `Err(Runtime)`
  "Unable to get property "{name}" of non-object "{dump}"." (unchanged text from `Php`).
* **S14.1.2** If the object answers `get_property(name) == None` the property **does not exist** and the result is
  `Err(Runtime)` "Unable to get property "{name}" of object "{class}"." (`Php`/`Js`: `null`). A property that exists with
  the value `null` is `null`. Hosts that want "absent property = null" return `Some(Value::Null)`.
* **S14.1.3** `?.` and `??` as in section 7. The access policy (`AccessPolicy`) is consulted **before** the lookup, exactly as
  today, so `AccessDenied` wins over "unknown property".

### 14.2 Method calls

`o.m(args)`: `o` MUST be an object (`Err(Runtime)` "Unable to call method "{m}" of non-object "{dump}"."), and
`call_method` returning `None` is `Err(Runtime)` "Unable to call method "{m}" of object "{class}"." (unchanged text). Arguments
are evaluated left to right before the call; host errors propagate unchanged. Strict does not type-check host method
arguments or results.

### 14.3 `ArrayAccess` objects

`o[k]` with `o.is_array_access()`: `k` MUST be an `int` or `string` (`Err(Type)` "Cannot access offset of type {T} on {class}"
otherwise); the host's `offset_get` decides absence (it keeps its own `Value::Null` default; Strict does not wrap it).
An object that is not `ArrayAccess` is `Err(Runtime)` "Unable to get an item of non-array "{dump}"."

### 14.4 Variables

Section 7.3. A variable's value is used as is; a host value that violates the model (a non-finite float) is handled by 4.2.

## 15. Built-in functions

A Strict instance registers exactly these built-ins (order as listed). `constant()`, `enum()` (deprecated in the engine
and a door to host state) and the `Js`-only `now()`/`isset()` are **not** registered; register
`ConstantFunctionProvider` yourself if you need constants, and use `x != null` or `??` instead of `isset`.
All built-ins check their arity and kinds strictly; arity errors are `Err(Type)` "{fn}() expects exactly {n} argument(s), {m}
given" (`at least 1 argument` for `min`/`max`).

| function | arguments | result | errors |
|---|---|---|---|
| `min(...)`, `max(...)` | one `array`, or two or more values; every value a number, or every value a string | the smallest/largest **value as is** (`max(2, 1.5)` is the `int` `2`, `max(1, 2.0)` is `2.0`) | empty array: `Err(Value)` "{fn}(): Argument #1 ($value) must contain at least one element"; single non-array: `Err(Type)` "{fn}(): Argument #1 ($value) must be of type array, {T} given"; mixed or invalid kinds: `Err(Type)` "{fn}(): Values must all be numbers or all be strings, {A} and {B} given" ({A}: type of the first value, {B}: the first one that does not match it) |
| `count(a)` | `array` | `int` | `Err(Type)` "count(): Argument #1 ($value) must be of type array, {T} given" |
| `len(s)` | `string` | `int`, code points (11.2) | `Err(Type)` "len(): Argument #1 ($value) must be of type string, {T} given" |
| `str(v)`, `int(v)`, `float(v)` | 11.3 | | 11.3 |
| `intdiv(a, b)` | `int`, `int` | `int` (10.3.2) | `Err(Type)` "intdiv(): Argument #1 ($num1) must be of type int, {T} given" (`#2 ($num2)`), `Err(DivisionByZero)`, `Err(Arithmetic)` |
| `floor(x)`, `ceil(x)`, `round(x)` | `int` or `float` | `int` (always): `floor` toward -inf, `ceil` toward +inf, `round` half away from zero; an `int` argument is returned as is | `Err(Type)` "{fn}(): Argument #1 ($num) must be of type int\|float, {T} given"; result outside `i64`: `Err(Value)` "{fn}(): Result does not fit in a 64-bit integer" |

**Name collisions:** functions registered after the built-ins replace them (existing rule), and `MathProvider` also defines `floor` and `round`
(PHP semantics, returning `float`). Registering it in a Strict instance silently swaps the strict `floor`/`round` for the coercing ones;
hosts should not register it, or should register it under an `AccessPolicy` that denies those names (Q10).

Host functions (`ExpressionFunction`, providers) are unchanged and are **not** made strict: they receive the evaluated
`Value`s and apply their own rules (the `StringProvider`, `ArrayProvider`, `MathProvider`, `DateProvider` coerce like PHP's
weak mode). A deployment that needs the guarantees of Strict should allow-list functions with `AccessPolicy` and treat the
providers as host code. A typed provider for Strict is future work (Q10).

## 16. Error catalogue

Single source of truth for kinds and messages. `{dump}` is `Node::dump()` of the receiver. Only `Strict`-specific or
`Strict`-parameterised messages are new; every row marked *reused* is byte-for-byte what `Php` produces today.

| # | `Error` variant | Message template | Raised by |
|---|---|---|---|
| E1 | `Type` | `Unsupported operand types: {L} {op} {R}` (*reused shape*) | binary `+ - * / % ** ~ & \| ^ << >> < > <= >= .. matches` on a kind pair not accepted |
| E2 | `Type` | `Unsupported operand type for unary "{op}": {T}` | unary `- + ~` |
| E3 | `Type` | `Operator "{op}" expects a bool operand, {T} given` | `not ! and && or \|\| xor ?` (and `?:` in 6.3) |
| E4 | `Type` | `{fn}(): Argument #{n} (${name}) must be of type {types}, {T} given` (*PHP shape*) | `contains/starts with/ends with` (`str_contains`...), `in` (`in_array`, `#2 ($haystack)`), built-ins |
| E5 | `Type` | `{fn}() expects exactly {n} argument[s], {m} given` / `... at least 1 argument, 0 given` | arity of built-ins |
| E6 | `Type` | `Cannot access offset of type {T} on {array\|class}` (*reused*) | non-`int`/`string` key |
| E7 | `DivisionByZero` | `Division by zero.` / `Modulo by zero.` (*reused*) | `/`, `intdiv`; `%` |
| E8 | `Arithmetic` | `Integer overflow: {expr}` ; `Float result is not finite: {l} {op} {r}` ; `Negative exponent with integer operands: {l} ** {r}` ; `Bit shift count {n} is out of range 0..63` | 10.2, 10.5, 10.4, 12 |
| E9 | `Value` | `Float operand must be finite, {repr} given` ; built-in domain errors of 11.3 and 15 ; `The range has N elements, more than the 1000000 this implementation allows` (*reused*) | 4.2, `int/float/floor/...`, `..` |
| E10 | `Runtime` | `Undefined variable "{name}".` ; `Unable to get property "{p}" of non-object "{dump}".` (*reused*) ; `Unable to get property "{p}" of object "{class}".` ; `Unable to call method "{m}" of non-object "{dump}".` (*reused*) ; `Unable to call method "{m}" of object "{class}".` (*reused*) ; `Unable to get an item of non-array "{dump}".` (*reused*) ; `Undefined array key {key}.` | sections 7, 13, 14 |
| E11 | `Syntax` | `The "?:" operator is not available in the Strict dialect` ; `The integer literal "{lit}" is out of the 64-bit range` ; `The float literal "{lit}" is out of range` ; invalid `matches` pattern (*reused*) | S5.1, S5.2, S5.3, 11.4 |
| E12 | `Logic` | `The Strict dialect does not support compile().` | section 18 |

Which error wins when several apply: **(1)** `Limit`/`Cancelled`/`AccessDenied` as today; **(2)** errors from evaluating an operand,
left to right; **(3)** operand *kinds* (E1/E2/E3/E4/E6) with the pair reported as a whole; **(4)** non-finite operand (E9);
**(5)** division by zero, **(6)** overflow / non-finite result. So `'a' / 0` is E1, `1 / 0` is E7, `x + 'a'` with a `NaN` `x` is E1.

## 17. Order of evaluation

Left to right, depth first, as in `Php`. `and`, `or`, `??`, `?.` and the ternary short-circuit as described. Both operands of
every other binary operator are evaluated **before** their kinds are checked, so `(1 / 0) + 'a'` is `Err(DivisionByZero)` and
`'a' + (1 / 0)` is `Err(DivisionByZero)`; `'a' + 1 + (1 / 0)` is `Err(Type)` because `('a' + 1)` fails before the third operand is
reached. Function arguments are evaluated left to right, then the function runs.
Every node costs one operation in the budget, exactly as in the other dialects (the cost model is dialect independent).

## 18. Compilation, dump and serialization

### 18.1 `compile()` is not supported

`ExpressionLanguage::compile` on a Strict instance returns `Err(Logic)` "The Strict dialect does not support compile()."
(and `lint`/`parse` keep working). Decision and justification:

* `compile()` means "emit PHP/JS source for another runtime" and Rust cannot execute it, so the output is only as good as
  its fidelity. The natural PHP output of `a + b` is `($a + $b)`, which *coerces*: shipping it for a Strict expression would
  give a different answer from `evaluate()` on exactly the data Strict exists to make safe. Silent divergence is the worst
  outcome for this dialect.
* "PHP with checks" needs a runtime support library (`\Strict::add($a, $b)`, checked overflow, kind checks) that this crate
  cannot ship, version, or test against real PHP in its CI; and "a documented subset where PHP semantics coincide" cannot be
  decided without knowing the operand kinds, i.e. without a schema (that is a `validate`-era feature, Q8).
* A hard error is cheap to relax later (it is a new capability); a wrong emitter is expensive to retract.

`CompiledExpressionLanguage::precompile` and `dump_compiled` MUST treat every expression of a Strict instance as "cannot be
compiled" (the existing contract: such expressions are left out and evaluated by the decorated instance), and MUST NOT parse them
with a `Php` parser (the parser it builds today ignores the instance dialect), otherwise a precompiled tree would bypass S5.1-S5.3.

### 18.2 `dump()`

`Node::dump()` is unchanged and dialect independent for Strict: it uses the `Php` text form (`dump_with(Dialect::Strict)` is
`dump_with(Dialect::Php)`). Round trip: `parse(dump(parse(e)))` is the same tree in Strict, including `Constant(Int(i64::MIN))`
(dumped as `-9223372036854775808`, which re-parses to the folded constant by S5.2). The `api` vectors fix 14 dumps.

### 18.3 Serialization (`serde` feature)

`SerializedParsedExpression` is dialect agnostic. A tree parsed under `Php` and evaluated under Strict is evaluated by the
Strict rules (a `Float` constant stays a float; an elvis node follows 6.3). Hosts that need "this tree is valid Strict" use
`lint` on the source.

## 19. Interaction with the existing machinery

### 19.1 Dialect plumbing, cache

* `Dialect::Strict` MUST be part of `ExpressionLanguage::cache_namespace()`. Today the namespace embeds `{:?}` of the dialect,
  so the variant name `Strict` is enough, and a regression test MUST pin that (shared cache, same source, `Php` and
  `Strict` instances get independent entries; extend `tests/cache_isolation.rs`). This matters: S5.1-S5.3 make *parsing*
  differ, so a cached `Php` tree for `a ?: 1` or `9223372036854775808` must never be served to a Strict instance.
* `set_dialect(Dialect::Strict)` follows the existing rule (before the first parse). `install_dialect` re-registers the
  dialect's built-ins (section 15) and removes the previous dialect's.
* `PreparedExpression` snapshots the dialect as today; `evaluate`, `evaluate_many`, `evaluate_many_parallel`, `evaluate_with_report`
  and cancellation behave identically (only the per-record result differs).

### 19.2 Limits

Unchanged and dialect independent: `max_expression_length`, `max_tokens`, `max_ast_depth/nodes`, `max_eval_depth`, `max_operations`,
`max_function_calls`, `max_property_accesses`, `max_method_calls`, `max_array_size`, `max_string_length`, `max_range_length`,
`max_total_size`, regex limits, cancellation. Strict-specific notes: `~` and `str()` check `max_string_length` before building;
`..` checks `max_range_length` before allocating; `matches` uses the `RegexLimits` as today; the deterministic budget is
charged per node as today, so an expression costs the same under `Php` and `Strict`. `ExecutionLimits::untrusted()` is the
recommended companion profile.

### 19.3 Access policy

Unchanged: the checks run at the same points (parse time for functions; evaluation time for properties, methods, constants).
Order for property reads: policy check, then existence (so `AccessDenied` is reported rather than "unknown property").

### 19.4 `analyze` and `validate`

* `analyze(expr)` parses in Strict and reports the same structure as for `Php`: variables, property paths, calls, operators,
  definite vs potential dependencies (short-circuit rules of `and`/`or`, `? :`, `??`, `?.` are identical), spans. For any
  expression that parses in both dialects the `Analysis` is identical; for `a ?: b` and out-of-range literals `analyze`
  returns the parse error. Property to test: section 21.4, P13.
* `validate(expr, &schema)` (in progress on this branch: `src/schema.rs`, `src/diagnostics.rs`, codes `EL001..EL010`) uses the
  dialect of the instance. In `Php`/`Js` an implicit coercion is at most a warning or hint (`'5' + 3` works); in Strict **every
  kind pair that section 10-13 rejects is a definite runtime error, so it MUST be reported as `Severity::Error` (EL006)**,
  never as warning/hint, whenever the schema determines both kinds. The table lists what a schema can turn into a static
  finding. `S` = detectable from types alone, `C` = needs constant folding of literals, `R` = runtime only.

| Strict runtime error | Static | Code (existing / proposed) | Needs |
|---|---|---|---|
| operand kinds of `+ - * / % ** ~ & \| ^ << >> < > <= >= .. matches contains starts ends` | S | EL006 error | both operand types known |
| non-`bool` condition of `not ! and or xor ? :` | S | EL006 error | operand type known |
| `%`, bit operators, shifts on a `float`-typed operand | S | EL006 error | float type |
| `in` with a non-array right side | S | EL006 / EL010 | right type |
| `==`/`!=` where the operand types can never be equal (`string == int`, `bool == int`...) | S | EL008 warning (always false) | both types known; `null` excluded |
| unknown property / method of a closed object type | S | EL002 / EL003 | closed object |
| property, index or method on `T \| null` without `?.` | S | EL009 warning (error when always `null`) | optional type |
| `.name` on an array type, `[k]` on an object or string type | S | EL010 | type |
| undefined variable (closed schema) | S | EL001 | closed schema; `prepare` at run time |
| built-in call with wrong kinds/arity (`len(5)`, `count('a')`, `intdiv(1.0, 2)`) | S | EL004 / EL005 error | Strict `FunctionSignature`s (below) |
| division or modulo by a literal zero, literal shift count outside 0..63 | C | new, proposed `EL011` "constant expression always fails" | constant folding |
| integer overflow of a constant subexpression (`2 ** 63`, `9223372036854775807 + 1`) | C | `EL011` | constant folding |
| invalid `matches` pattern literal | C | new, proposed `EL012` | right operand is a string literal |
| non-boolean `??`/`?.` guard on a non-nullable type (dead code) | S | hint, proposed `EL013` | optional/non-optional types |
| duplicate literal hash keys, `Key::Int(1)` vs `Key::Str("1")` confusion | C | warning, proposed `EL014` | literal keys |
| literal range `a..b` with `a > b` (empty by definition) | C | hint (`EL014`) | literals |
| missing key of a closed hash type; list index out of range | S only with closed/fixed types | EL002 / n/a | closed types; otherwise R |
| integer/float overflow or non-finite result on data; division by a zero from data; shift counts from data | R | n/a | |
| `Undefined array key` on open data; `int()`/`float()` string parse failures | R | n/a | |
| `Limit`, `Cancelled`, `AccessDenied`, host function errors | R | n/a | |

**Status of this section in the implementation.** `validate` in a Strict instance reports as `EL006` *errors* the operand
kinds that sections 10, 11 and 12 reject, for the operators `+ - * / % ** ~ & | ^ << >>`, unary `- + ~`, `matches`,
`contains`, `starts with`, `ends with` (including `%` and the bit operators on a `float`), and types the results as in
the second table below for those operators (`/` is `float`, `matches` is `boolean`). It never reports anything for a
valid Strict expression. **TODO (not implemented, so `validate` is silent there):** non-`bool` conditions of
`not ! and or xor ? :`; `in` with a non-array right side beyond the existing `EL010`/`EL006` check; `<`, `>`, `<=`, `>=`
and `..` kind pairs; the Strict `EL008` rule for `==` across kinds (the `Php` rule is used, so `'1' == 1` is not
flagged); the `FunctionSignature`s of the built-ins are the strict ones (`len(string)`, `count(array)`...) and are
checked as for any function; the constant-folding codes `EL011`-`EL014`.

The proposed codes are suggestions pending the `validate` owner; codes, once allocated, never change meaning.
`FunctionSignature`s (`signatures.rs`) today "describe what the implementations accept (PHP 8 weak-mode coercion
included)": Strict needs its own table for section 15 with the strict kinds (`len(string)`, `count(array)`, ...), and `validate` in
Strict should also type the results:

| expression | static result type |
|---|---|
| `int + - * int` | `integer`; with a `float` operand `float`; `number` stays `number` |
| `/`, `**` with a float | `float` |
| `int ** int` | `integer` (error if the exponent is negative: only decidable when literal) |
| `%`, `& \| ^ << >>`, unary `~`, `intdiv`, `len`, `count`, `floor/ceil/round`, `int()` | `integer` |
| `~`, `str()` | `string` |
| comparisons, `== !=`, `in`, `contains`..., `matches`, `not and or xor` | `boolean` |
| `a..b` | `integer[]` |
| `a ?? b` | `(type of a without null) \| type of b` |
| `c ? x : y` | `union(x, y)`; `c ? x` is `optional(x)` |

### 19.5 `prepare`, `lint`, `parse`

`lint` and `parse` run the Strict parse checks (S5.1-S5.3) and so reject at "lint time" what would never evaluate. `prepare` is
unchanged except for S7.3 (declared-but-missing variables are *undefined*, not `null`). `prepare`d `Names` are validated as
today.

## 20. Implementation notes (non-normative)

Guidance for whoever implements this; none of it is a requirement beyond the behaviour above.

1. **Add the variant last.** First release `#[non_exhaustive]` on `Dialect` (Q9), then add `Strict` in a minor release. The
   in-crate exhaustive uses are few: `src/parser.rs` (`match self.dialect { Php => ..., Js => ... }`), `builtin_functions`,
   `install_dialect`, `node.rs`/`compiler.rs` comparisons (`== Dialect::Js`, which are safe: Strict falls in the `Php`
   branch by default, which is the intent for lexing, parsing and `dump`).
2. **Do not edit the `Php`/`Js` paths.** Put the Strict value rules in a new module `src/strictops.rs` (beside `jsops.rs`) with
   `add/sub/mul/div/modulo/pow/neg/plus/bit_not/bit_op/compare/eq/concat/range/in/min/max` and a
   `fn eval_binary_strict(op, l, r, ctx)` / `eval_unary_strict`. In `evaluate.rs`, dispatch once at the top of
   `eval_node`/`evaluate_binary`/`evaluate_link` (`if ctx.functions.dialect() == Dialect::Strict { return strict::... }`). The
   existing differential suites (`tests/differential*.rs`, `tests/ts_*.rs`, the three fixtures) then stay byte-identical, which
   is the proof that `Php` and `Js` did not change; CI MUST run them unchanged (`tools/regen-fixtures.sh --check`).
3. **Lexer/parser:** reuse the `Php` lexer for `Dialect::Strict` (`Lexer::with_dialect(Strict)` behaves as `Php`). The S5.x checks live
   in the parser (the `?` handling in `parse_conditional_expression`, the number token in `parse_primary_expression`/unary).
   The out-of-range integer needs the lexer to keep the literal text: today `parse_number` turns it into a `Float`; Strict
   must see the original text (a `TokenValue::BigInt(String)` or a check on the token text for the Strict dialect).
4. **`Object::get_property`** already distinguishes `None` (undefined) from `Some(Value::Null)`; `DynObject` and any `Object`
   impl need no change. `Values` already distinguishes missing from `null`.
5. **Float to string:** `format!("{}", f)` plus `.0`; it never uses exponents. Diagnostics use `ops::float_repr`.
6. **Where the old behaviour lives:** `ops::to_bool`, `ops::loose_eq`, `ops::compare`, `ops::to_php_string`, `ops::string_arg`, `ops::range_with`,
   `ops::in_array_strict`, `ops::array_get`, `Key::from_value`: none of them is used by Strict.
7. `Key`: add a `Key::strict_from_value(&Value) -> Result<Key>` (Int -> Int, String -> Str verbatim, else E6) instead of changing
   `Key::from_value`.
8. Cost: Strict adds one `dialect() == Strict` test at the top of the three hot functions, a predictable branch, not measurable
   next to the per-node budget tick; confirm with the `evaluate` benchmark before merging.

## 21. Test plan

### 21.1 Vectors (`docs/strict-vectors.json`)

626 vectors in 14 groups (lit, null, truth, eq, cmp, arith, str, bit, coll, obj, order, host, tbl, api). Schema and value encoding are in the file header. Expectations were written by
hand from this specification (they are not generated by any implementation), and then cross-checked by running the crate:
of the 325 vectors that expect a value and need no `declare`, 232 return exactly the same value under `Dialect::Php`; 43 call a
Strict-only function (`str`, `int`, `float`, `len`, `intdiv`, `floor`, `ceil`, `round`); the other 50 are intentional divergences
(equality across kinds, exact int/float comparison, string ordering, `/` as float, `matches` as `bool`, empty descending ranges,
`i64::MIN`, hash keys). Of the error vectors, 51 also fail under `Php` with the identical message (the *reused* messages of
section 16); the rest differ by design. The rows of the section 3 table were also run on PHP 8.5 and Node 24 for the raw operators.

Harness sketch (the real one is `tests/strict.rs`, which also runs every vector through `prepare` and checks that the
outcome is the same; it uses the existing `serde_json` dev-dependency):

```rust
// for each vector in docs/strict-vectors.json (skip entries with "api"; handle those in tests/strict_api.rs)
let el = ExpressionLanguage::with_dialect(Dialect::Strict);        // default limits, allow-all policy
let vars = decode_values(&v["vars"]);                              // null/bool/int/{"float"}/{"int"}/{"hash"}/{"object"}
let got = match v.get("declare") {
    Some(names) => el.prepare(expr, &names_of(names)).and_then(|p| p.evaluate(&vars)),   // absent vars stay absent
    None => el.evaluate(expr, &vars),
};
match (v.get("ok"), v.get("error"), got) {
    (Some(exp), _, Ok(actual))  => assert!(same_kind_and_value(exp, &actual)),   // 3 != 3.0 here; NaN equals NaN here
    (_, Some(e), Err(err))      => { assert_eq!(err.kind(), e["kind"]);
                                     match e.get("message") { Some(m) => assert_eq!(err.message(), m),
                                                              None => assert!(err.message().starts_with(e["message_prefix"])) } }
    (exp, e, got)               => panic!("{expr}: expected {exp:?}/{e:?}, got {got:?}"),
}
```

`same_kind_and_value` compares kinds first (an `Int(3)` result for a `{"float":"3.0"}` expectation is a failure): do not use
`Value::eq` (which is `===` for non-floats but treats the kinds loosely only through `PartialEq` of `Float`).
The vectors that need a deliberately distinct object per variable (`u == w`) rely on each `{"object": ...}` occurrence being built
separately; an object value is `DynObject::new(class).property(..).method(name, |_| Ok(returned.clone()))`.

### 21.2 Kind matrix (generated, exhaustive)

For every binary operator `op` and every ordered pair of kinds out of {`null`, `bool`, `int`, `float`, `string`, `array`, `object`}
(49 pairs) evaluate `a op b` with a representative value of each kind (`null`, `true`, `1`, `1.5`, `'a'`, `[1]`, an object). The
expected outcome is derived from the tables of sections 8-13 (accepted pairs per operator; everything else `Err(Type)` with the E1
message; `==`/`!=`/`===`/`!==`/`in`/`not in`/`and`/`or`/`xor` per their own rules). This catches an accidental "coercion path"
that no hand-written vector thinks of. Same for unary `- + ~ not !` and for the seven function argument kinds of every built-in.

### 21.3 Regression guards

* The existing suites for `Php` and `Js` run unmodified and green (fixtures reproducible with `tools/regen-fixtures.sh --check`).
* `tests/cache_isolation.rs`: shared `ArrayCache`, one source (`a ?: 1`), `Php` returns `1`-ish and `Strict` returns the syntax
  error, in both orders; `cache_namespace()` differs for `Php`, `Js`, `Strict`.
* `Dialect` exhaustive-match compile test (external crate matches with a wildcard arm once `#[non_exhaustive]` lands).
* Fuzz targets (`fuzz/`): add Strict to `evaluate`, `parser`, `roundtrip`; invariants: no panic, `Ok(Float)` is finite,
  `parse(dump(parse(e)))` is stable, evaluation twice gives the same result.

### 21.4 Properties (proptest, `tests/property.rs` style)

Let `K` be the *Strict-typable fragment*: expressions generated from a typed grammar (each subexpression has a static kind from
{`int`, `float`, `bool`, `string`}, operators applied only to accepted kinds, divisors and shift counts nonzero/in range).

* **P1 Agreement on the common fragment.** For `e` in `K` restricted to operators where `Php` does not coerce and does not
  differ by design (`+ - *` on ints without overflow and on floats, `< > <= >=` and `==` on same-kind operands, `and or not` on bools,
  `~` on strings, `in` on same-kind needle and elements, `contains/starts with/ends with` on strings, `%` on ints), `Strict(e)` and
  `Php(e)` return values that are `==` in Strict **and of the same kind**, or both error with the same variant. Known, intentional
  exceptions (excluded from the generator): `/` (always `float`), `**` with negative exponents, `..` descending, `matches`
  (`bool` vs `int`), `===` between `int` and `float`, `in` between `int` and `float`, string ordering of numeric-looking strings,
  hash-key normalisation.
* **P2 Type stability.** For every operator, the kind of the result is a function of the operand kinds only: over random values of
  the same kinds, all successful results have the same kind (`/` -> `float`; `int ** int` -> `int`; etc.).
* **P3 Equality is an equivalence and total.** For arbitrary values (excluding NaN): `a == a`; `a == b <=> b == a`;
  `a == b && b == c => a == c` (this fails if `int`/`float` equality goes through `as f64`); `a == b` never errors; `(a != b) == !(a == b)`;
  `a === b` is the same as `a == b`.
* **P4 Ordering is a total order on numbers and on strings.** For finite numbers exactly one of `<`, `==`, `>` holds and `<=` is
  `< || ==`; consistent with `==` for `int`/`float` pairs; for strings `<` agrees with `str::cmp` (bytewise) and with comparing
  `chars()` sequences.
* **P5 No coercion.** For every operator and every kind pair not accepted in the tables, the result is `Err(Type)` (21.2), and no
  accepted pair mixes kinds other than `int`/`float`.
* **P6 Checked arithmetic.** For random `i64` `a, b`: `a + b` is `Ok` iff `a.checked_add(b)` is `Some` and equals it (same for `-`, `*`;
  `**` with small exponents; unary `-`); an error is `Arithmetic` with the E8 message. `a % b` is `Ok` iff `b != 0`.
* **P7 Finite floats.** No successful evaluation returns a non-finite float, whatever the (finite) inputs.
* **P8 Short-circuit.** `false and E` and `true or E` do not evaluate `E` (a counting host function proves it); `null ?? E`
  evaluates `E`, `x ?? E` for non-null `x` does not.
* **P9 `??` is exactly absence.** `x ?? d` equals `d` iff `x` is `null` or absent per S7.1.2; for every wrong-kind receiver it
  errors.
* **P10 Round trips.** `parse(dump(parse(e)))` equals `parse(e)` (including `i64::MIN`); `Node::map` identity preserves results;
  serialized -> deserialized trees evaluate identically (`serde` feature).
* **P11 Prepared equals evaluate.** `prepare(e).evaluate(v)` equals `evaluate(e, v)`; `evaluate_many` equals a loop; `evaluate_many_parallel` equals
  `evaluate_many`.
* **P12 Determinism and budget.** Two evaluations are identical (results and `ExecutionReport` counters); the operation count of `e`
  is the same under `Php` and `Strict` when both succeed.
* **P13 Analysis independence.** For every `e` that parses under both, `analyze` under `Php` and `Strict` returns equal `Analysis`
  values.
* **P14 Strict is never more permissive about kinds.** For `e` in the matrix generator: if `Strict(e)` is `Ok`, then every operator
  application in its evaluation trace had kind-exact operands (or the `int`/`float` pair); a tracing evaluator (test-only) records them.
* **P15 Conversion round trips.** `int(str(n)) == n`; `float(str(f)) == f` for finite `f`; `str(int(s)) == s` for canonical decimal `s`;
  `len(a ~ b) == len(a) + len(b)`.
* **P16 Cache isolation.** The same source under `Php` and `Strict` sharing one cache never returns the other's tree (21.3).

## 22. Migration and compatibility

### 22.1 Breaking-change hygiene

* Adding a variant to `Dialect` is a breaking change for **exhaustive `match`es in downstream crates** (and, inside this crate, for the
  one in `parser.rs`). Recommendation: release `#[non_exhaustive]` on `Dialect` in a version of its own (a cheap, mechanical break,
  already the policy for `Error` and `ExecutionLimits`), then add `Strict` in the next minor. Until 1.0 both are allowed by semver;
  doing them separately keeps the diff reviewable and lets downstream fix wildcards once.
* No existing behaviour changes: default is still `Dialect::Php`; `Functions::from_iter` still builds `Php`; serialized trees
  and cache namespaces for `Php`/`Js` are byte-identical to today (the namespace string for them is unchanged).
* New public API is limited to the enum variant and, if desired, a `Dialect::is_strict()` convenience; everything else is internal.

### 22.2 Porting a rule from `Php` to `Strict`

| In `Php` | In `Strict` |
|---|---|
| `name ?: 'anon'` | `name ?? 'anon'` (null), or `len(name) > 0 ? name : 'anon'` (empty) |
| `if total` / `total ? a : b` with an int | `total != 0 ? a : b` |
| `'Total: ' ~ total` | `'Total: ' ~ str(total)` |
| `qty * '2'`, `'5' + 3` | `qty * int('2')`, `int('5') + 3` (or fix the data) |
| `a / b` expecting an int | `intdiv(a, b)`, or `a / b` and accept a float |
| `a / b` where `b` can be `0` | unchanged (`DivisionByZero` in both), but check `b != 0` first |
| `x === 1` | `x == 1` (`===` is an alias; `1 === 1.0` is now `true`) |
| `user.nickname` (maybe missing) | `user.nickname ?? 'n/a'` |
| `rows[3]` (maybe out of range) | `rows[3] ?? null` |
| `s matches '/x/'` returning `1` | returns `true`; `matches(...) == 1` becomes `matches(...)` |
| `3..1` expecting `[3, 2, 1]` | not available; build ascending |
| `[a] + [b]` array union | not available |
| `'a'..'c'` | not available |
| `strlen(s)` (StringProvider) | `len(s)` for code points; `strlen` still works as host code (bytes) |
| `isset(x)` (`Js`) | `x != null` (value known) or `x ?? false` |

A migration aid worth writing (not part of this spec): a command that takes a corpus of stored expressions and the sample records,
evaluates each under `Php` and `Strict`, and prints the expressions whose results differ or that error, which is exactly the
differential harness the crate already has, pointed at user data.

### 22.3 Versioning

`Strict` ships as **0.x experimental** until the vectors have been through one real corpus. Any change that alters a vector result is a
breaking change of the dialect and bumps a `STRICT_SPEC_VERSION` constant (proposed, `format` in the vectors header is its test twin),
so stored rules can be pinned to the semantics they were validated under.

## 23. Open questions

Each with a recommendation; the spec above implements the recommendation.

**Resolution of the open questions: every recommendation was accepted and is implemented** (Q1 cross-kind `==` is `false`;
Q2 `===`/`!==` are aliases; Q3 `/` is always a `float` and `intdiv` exists; Q4 descending ranges are empty; Q5 literal keys
are never normalised, `Key::strict_from_value`; Q6 an undefined variable is an error; Q7 non-finite floats are checked per
operator; Q8 `compile()` is unsupported, `Error::Logic`; Q9 `Dialect` is `#[non_exhaustive]` (a breaking change recorded in
the `CHANGELOG`, made in the same unreleased version as the variant, not in a release of its own); Q10 no `Strict*Provider`s,
the providers are not registered in Strict; Q11 no string indexing; Q12 no `has_key`/`fmod`; Q13 `?:` is a syntax error;
Q14 a dialect, in `src/strictops.rs` behind one dispatch point; Q15 `str(float)` is shortest positional; Q16 `i64::MIN` is
folded; Q17 code points; Q18 `xor` is kept; Q19 `tests/strict.rs` consumes the file; Q20 `precompile` leaves Strict out).

Where the text left a detail open, the implementation took this reading (none of them contradicts a vector):

* `min`/`max` error `{B}`: the first value, after the first, whose class (number, string, other) differs from the first
  value's; when the first value is neither a number nor a string, the second value (or the first one again for a
  one-element array): `max([true])` is "... bool and bool given".
* The receiver of a method call is never absent: `x.m() ?? d` with `x` undefined is `Undefined variable "x".` (and with `x`
  `null`, "non-object", S7.1.4); a property or index chain under `??` absorbs an undefined base variable (S7.1.2).
* The literal in S5.2/S5.3 messages is the source text of the token, separators included (`9_223_372_036_854_775_808`).
* `in` with a `float` needle and an integer range is true when the float is integral and inside the range.
* A host float that is non-finite is checked by `str`, `int`, `float`, `floor`, `ceil`, `round`, `min`, `max`, unary `-`/`+`,
  arithmetic and ordering (4.2.2); `==`, `!=`, `in` and reading a variable never inspect it.
* `Dialect::is_strict()` was not added.
* The fuzz targets (`fuzz/`) run the three dialects; the "`Ok(Float)` is finite" invariant is asserted when the input values
  are finite.

| # | Question | Recommendation |
|---|---|---|
| Q1 | Cross-kind `==`: `false` (chosen) or `Err(Type)`? | `false`, with `EL008` as the safety net in `validate`. Revisit only if real corpora show silent `false` bugs that a schema did not catch; then add a **per-instance flag** rather than a new dialect. |
| Q2 | Keep `===`/`!==` as aliases, or reject them in Strict? | Keep as aliases in the first release (zero cost, easy porting); lint-warn (`validate` hint) that they equal `==`. Reject in a later version if the alias causes confusion (`1 === 1.0`). |
| Q3 | `/` always `float`, vs exact-int-else-float, vs error on inexact. | Always `float` + `intdiv`. Predictability is the dialect's point. Consider a `div` keyword only if users ask. |
| Q4 | Descending ranges (`3..1`): empty (chosen) or `[3,2,1]`. | Empty. `1..n` with data `n = 0` must not give `[1, 0]`. |
| Q5 | Hash key normalisation: Strict never normalises, but `Value::hash`/`Key::from_str` (host side) turn `"12"` into `Int(12)`. | Keep Strict literals un-normalised; add `Key::strict_from_value`; document that host-built hashes keep PHP normalisation; consider a `Value::hash_strict` helper. A normalisation-free host path is a separate change. |
| Q6 | Undefined variable: error (chosen) or `null` as in `Php`. | Error. Missing data is the commonest rule bug; `??` is the opt-in. |
| Q7 | Non-finite floats from the host: per-operator check (chosen) vs scan on entry vs reject at the `Values` boundary. | Per-operator. A scan is O(size of data) per evaluation. A `Values::checked()` builder for hosts that want the boundary check is optional later. |
| Q8 | `compile()`: unsupported (chosen) vs PHP with a helper library vs subset with a schema. | Unsupported now. Revisit with a schema: with all kinds known, emitting `\intdiv`, `+` with `PHP_INT_MAX` guards etc. becomes decidable, and the output can be tested against PHP in CI like the other dialects. |
| Q9 | `#[non_exhaustive]` on `Dialect` before adding `Strict`. | Yes, in a separate release (22.1). |
| Q10 | The providers (`StringProvider`, `ArrayProvider`, `MathProvider`, `DateProvider`) coerce like PHP. Provide `StrictProvider`s? | Not in v1. Document them as host code, ship the 12 built-ins of section 15, and write `StrictStringProvider` (`upper`, `lower`, `trim`, `substr` by code points, `split`, `join`) and a strict `MathProvider` once a real rule corpus shows which functions are needed. Policy allow-lists are the guard rail meanwhile. |
| Q11 | String indexing/slicing (`s[0]`): none in v1. | Keep none; `substr` by code points belongs to the string provider (Q10). |
| Q12 | `in` over a hash tests values, a key test needs a function; `%` has no float form. | Keep `in` = values (as PHP). Add `has_key(h, k)` and `fmod(a, b)` to the built-ins only if real rules need them (one more row each in section 15). |
| Q13 | Elvis `?:`: parse error (chosen) vs boolean-left only. | Parse error: the boolean-left form is redundant and the useful form is forbidden; a clear syntax error beats a data-dependent runtime one. Evaluator keeps the bool-left semantics for foreign trees (6.3). |
| Q14 | Strict as a dialect, or as a switch on `Php`/`Js` (`strict: true`)? | A dialect: it changes parsing (S5), built-ins (15), cache identity and `compile()`. Revisit the ROADMAP's "third dialect" note: with `Strict`, `evaluate.rs` has three branches, which is the signal to move to the `strictops.rs` module with a single dispatch point (section 20), still without a `ValueSemantics` trait. |
| Q15 | `str(float)` format: shortest positional (chosen) vs PHP `var_export` vs JS. | Shortest positional with `.0`: deterministic and exponent-free, trivially parseable by `float()`. |
| Q16 | `i64::MIN` literal folding (S5.2). | Keep the fold: otherwise the smallest `int` cannot be written and `dump` could not round-trip. |
| Q17 | Strings: code point order and length (chosen) vs UTF-16 (`Js`) or bytes (`Php`). | Code points: the only one that is not an artefact of a host runtime; equals bytewise UTF-8 order, so it is also cheap. |
| Q18 | Should `Strict` keep `xor`? | Keep: part of the shared grammar; only booleans. |
| Q19 | Where do the vectors live and who runs them? | `docs/strict-vectors.json`, consumed by `tests/strict.rs`; shipped in the repository but excluded from the crate package like `tests/fixtures/`. A second consumer (a JS or PHP port) can reuse the file as is. |
| Q20 | `Dialect::Strict` and `CompiledExpressionLanguage`: left out vs error. | Left out silently (existing contract), plus a doc note; an error would break code that decorates any instance generically. |

---

*Appendix A: vector groups.* `lit` literals and kinds · `null` · `truth` conditions and logic · `eq` · `cmp` ordering · `arith` ·
`str` strings, conversions, `contains`, `matches` · `bit` · `coll` collections, `in`, ranges, `min`/`max`, `intdiv`, rounding ·
`obj` objects, `?.`, `??`, undefined variables · `order` evaluation order · `host` non-finite floats · `tbl` the table of section 3 ·
`api` `dump`/`compile`/`lint`.

*Appendix B: places in the current code that define the behaviour Strict replaces* (for reviewers): `src/ops.rs` (`to_bool`, `to_num`,
`add`..`pow`, `loose_eq`, `compare`, `range_with`, `in_array_strict`, `to_php_string`), `src/evaluate.rs` (`evaluate_binary`, `evaluate_unary`,
`evaluate_link`, the `Conditional` arm), `src/value.rs` (`Key::from_value`), `src/function.rs` (`Dialect`, `builtin_functions`),
`src/language.rs` (`cache_namespace`, `install_dialect`), `src/parser.rs` (`parse_conditional_expression`, `token_to_value`), `src/lexer.rs`
(`parse_number`), `src/compiled.rs` (`precompile`).

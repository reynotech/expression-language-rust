# Fuzzing

[cargo-fuzz](https://rust-fuzz.github.io/book/cargo-fuzz.html) (libFuzzer) targets for `expression-language`.
They are a separate crate (this directory, its own `Cargo.toml` and an empty `[workspace]`), excluded from the
published package, and never built by `cargo test` in the repository root.

| Target | What it drives | What it asserts |
|---|---|---|
| `lexer` | `Lexer::tokenize`, both dialects, with and without the strict token / length limits | no panic; the stream ends with EOF; cursors never go backwards nor past the end; the limits are honoured |
| `parser` | `parse` and `lint`, both dialects, `untrusted()` and a deeper profile | no panic; bounded time |
| `evaluate` | `evaluate`, both dialects, `ExecutionLimits::untrusted()`, every provider, a small `Values` built from the input | no panic; operations charged never exceed the budget; the same input gives the same answer twice; `parse` + `evaluate_nodes` gives the same answer; bounded time |
| `compile` | `compile()` (PHP and JS source), `untrusted()` | no panic; deterministic; bounded time |
| `roundtrip` | `parse`, `dump()`, `tree()`, parse the dump again | `dump()` is idempotent, see "Known gaps" below |
| `serialized` | JSON node trees: arbitrary bytes as a payload, and a valid payload with byte edits (needs the `serde` feature, on by default here) | no panic while loading, dumping, evaluating and compiling what loads, within the deserialization limits |

Every target feeds the input to both dialects.

## Running

```sh
rustup toolchain install nightly --profile minimal
cargo install cargo-fuzz --locked

cargo +nightly fuzz list
cargo +nightly fuzz run evaluate                       # until it finds something or you stop it
cargo +nightly fuzz run evaluate -- -max_total_time=60 -timeout=10 -rss_limit_mb=4096
cargo +nightly fuzz run parser -- -jobs=4 -workers=4   # parallel
```

Run these from the repository root (or from `fuzz/`). A crash is written to
`fuzz/artifacts/<target>/crash-*` (`timeout-*` for a hang, `oom-*` for memory, `slow-unit-*` for a slow input);
the weekly workflow (`.github/workflows/fuzz.yml`) uploads that directory as an artifact.

### Input format

All targets read the expression text first. Optionally a `0xFF` byte (it cannot occur in valid UTF-8) follows,
and then bytes that describe the variables: pairs of (name `a`..`h` and kind, payload), see `values_from` in
`src/lib.rs`. Without them the variables are the fixed set the test fixtures use. `serialized` reads the
whole input as a payload, and, when it also parses as an expression, as that expression's tree plus edits.

## When it finds something

1. Reproduce: `cargo +nightly fuzz run <target> fuzz/artifacts/<target>/crash-<hash>`
2. Minimise: `cargo +nightly fuzz tmin <target> fuzz/artifacts/<target>/crash-<hash>`
3. Read the input: `cargo +nightly fuzz fmt <target> <file>` or `xxd <file>` (the text is the bytes up to a `0xFF`).
4. Add the smallest reproducer as a test in `tests/regressions.rs`. While the bug is open, mark it
   `#[ignore = "known bug: <ID>"]` and describe it in the doc comment; remove the attribute when it is fixed.
   Do not commit the raw crash file.
5. For a hang or out-of-memory, run the reproducer under `ExecutionLimits::untrusted()` in a test and check which
   limit should have stopped it.

## The corpus

The corpus is not committed. Generate its seeds before the first run:

```sh
python3 tools/make-fuzz-corpus.py --serialized
```

The seeds (`fuzz/corpus/<target>/seed-*`) are about a thousand expressions taken from the syntax
fixtures (`tests/fixtures/syntax.expected.json`, checked against real Symfony) and from the string literals of the
Rust ports of the Symfony PHP tests and of the TypeScript tests (`tests/*.rs`), plus a few dozen serialized trees
for `serialized` (`seed-json-*`). The same sources always give the same seeds. CI generates them on every run.

```sh
python3 tools/make-fuzz-corpus.py              # rebuild the seed-* files (content-addressed names)
python3 tools/make-fuzz-corpus.py --serialized # also regenerate the serialized trees (runs cargo)
python3 tools/make-fuzz-corpus.py --stats      # count only
```

To add a seed, write the expression in a test under `tests/` (a crash found by a fuzzer deserves a regression
test anyway). To shrink what a long run
discovered without losing coverage: `cargo +nightly fuzz cmin <target>`; to see how much of the crate it reaches:
`cargo +nightly fuzz coverage <target>`.

## Known gaps the targets deliberately skip

`roundtrip` checks the PHP dump of every tree, except the non-finite floats (`1e999` is dumped as `INF`, a name).
The JS dump follows the TypeScript port and does not read back for a few shapes, so the JS side is checked only on
dumps without them: hash literals (key order, repeated and computed keys), `??`, NUL escapes, `Infinity`/`NaN` and
member access on a literal. They are listed, with reproducers, in `tests/regressions.rs` (`DUMP-*`, `JS-DUMP-*`);
tighten `js_dump_is_checkable` in `fuzz_targets/roundtrip.rs` when one is fixed.

The fuzzers bound the work with `ExecutionLimits::untrusted()`. Host functions and objects are not sandboxed by the
engine (see `SECURITY.md`), and there are none in these targets beyond the bundled providers.

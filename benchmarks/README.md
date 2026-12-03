# Benchmarks

Reproducible measurements of where time and allocations go, taken **before** any optimisation (see
[`ROADMAP.md`](../ROADMAP.md), P1: no optimisation without numbers). Results and their analysis:
[`RESULTS.md`](RESULTS.md).

```
benches/                  Rust benchmarks (Criterion + a counting allocator)
  common/mod.rs             shared fixtures; reads benchmarks/expressions.json
  lexer.rs                  lexer throughput (bytes/s), small and large input, both dialects
  parser.rs                 runtime init, parse from tokens, lex+parse, cold, cached
  evaluate.rs               evaluation layers (M2), limits, arrays, objects, functions, variable clones, `x in a..b`, value inspection under `untrusted()`
  compile.rs                compile(): PHP vs JS source
  concurrency.rs            N threads sharing one ExpressionLanguage (cache mutex contention)
  allocations.rs            allocations and bytes per call (not Criterion: prints a table)
benchmarks/
  expressions.json          the expression list shared by Rust, PHP and Node
  summarize.py              target/criterion -> one JSON file
  results/                  raw numbers behind RESULTS.md
  compare/                  best-effort comparison with Symfony (PHP) and the TypeScript port (Node)
```

## Rust benchmarks

```sh
cargo bench                          # everything (about 15 minutes)
cargo bench --bench evaluate         # one target
cargo bench --bench evaluate -- 'evaluate/layers/php/rule_complex'   # one benchmark (regex filter)
cargo bench --bench allocations      # allocation table (a few seconds)
cargo bench --no-run --all-features  # only build them
cargo bench --all-features --benches -- --test  # run each once, without measuring (what CI does)
```

Criterion is configured for short but stable runs (0.5 s warm-up, 1.5 s measurement, 50 samples,
see `benches/common/mod.rs`). Override with Criterion's flags, for example
`cargo bench --bench evaluate -- --warm-up-time 3 --measurement-time 10 --sample-size 100`.
HTML reports are not generated (Criterion is built without `plotters`); the numbers are in
`target/criterion/**/new/estimates.json`:

```sh
python3 benchmarks/summarize.py > benchmarks/results/rust-criterion.json
```

Rules the benchmarks follow:

* Setup is never timed. Runtimes, parses, variables and objects are built before `b.iter`; where a fresh
  object is needed per iteration (`parser/cold`, `parse_tokens`) it is built in `iter_batched`'s setup.
* Runtime initialisation (`ExpressionLanguage::new()`), lexing, parsing and evaluation are separate groups.
* `evaluate/layers` runs the same tree four ways (`node`, `nodes`, `parsed`, `str`) so the cost of each
  layer around the evaluation is the difference between neighbours.
* Close other programs and plug in the laptop; a loaded machine shows up as wide confidence intervals.

`benches/allocations.rs` installs a counting `#[global_allocator]` (std `System` underneath). That needs
`unsafe impl GlobalAlloc`, which is allowed **only inside this bench target**; the library keeps
`#![forbid(unsafe_code)]`.

## Comparison with Symfony and the TypeScript port (best effort)

Not part of CI, needs checkouts and runtimes. Same expressions (`expressions.json`), parse once, evaluate many,
median of nine timed samples, `hrtime`.

```sh
# Symfony (real PHP implementation). SYMFONY_SRC is a checkout of symfony/expression-language.
git clone https://github.com/symfony/expression-language /tmp/sel && git -C /tmp/sel checkout a73323f
SYMFONY_SRC=/tmp/sel /opt/homebrew/bin/php benchmarks/compare/bench.php benchmarks/results/php.json
# the same with OPcache and the tracing JIT
SYMFONY_SRC=/tmp/sel /opt/homebrew/bin/php -d opcache.enable_cli=1 -d opcache.jit=tracing \
  -d opcache.jit_buffer_size=64M benchmarks/compare/bench.php benchmarks/results/php-jit.json

# TypeScript port (andreasnicolaou/typescript-expression-language), built once with tsc into a scratch dir
TS_SRC=/path/to/typescript-expression-language benchmarks/compare/build-ts.sh /tmp/ts-build
TS_BUILD=/tmp/ts-build node benchmarks/compare/bench.mjs benchmarks/results/node.json
```

`bench.php` replaces `symfony/cache`'s `ArrayAdapter` by a tiny in-memory PSR-6 pool (the checkout does
not ship `symfony/cache`). `bench.mjs` also reports `plain_js`: the port's own `compile()` output turned
into a function once, the practical ceiling for "JavaScript operator semantics".

Cross-language numbers are indicative only: different runtimes, different value models (PHP arrays and
JS objects vs `Value`), a JIT with warm-up on one side. Compare the *shape* (which stage dominates), not
the absolute ratios.

Other Rust expression crates were **not** benchmarked: none is in the local cargo registry cache besides
`cel` (a different language, not an apples-to-apples comparison), and fetching crates just for a
marketing table is outside the purpose of this suite.

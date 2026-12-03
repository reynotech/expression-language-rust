// Microbenchmark of the TypeScript port (typescript-expression-language) on the shared
// expression list, plus a plain-JavaScript baseline (the port's own compile() output,
// turned into a function once: roughly the ceiling for "JS operator semantics").
//
//   TS_BUILD=/path/to/ts-build node benchmarks/compare/bench.mjs [out.json]
//
// TS_BUILD is the directory produced by benchmarks/compare/build-ts.sh (it contains `out/index.js`).
// Same split as the Rust benches: lex_parse, cold, cached, node, evaluate (see bench.php).
import { createRequire } from 'node:module';
import { readFileSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const here = path.dirname(fileURLToPath(import.meta.url));
const build = process.env.TS_BUILD;
if (!build) { console.error('Set TS_BUILD (see build-ts.sh)'); process.exit(1); }
const require = createRequire(path.join(build, 'package.json'));
const { ExpressionLanguage, Lexer, Parser } = require(path.join(build, 'out/index.js'));

const doc = JSON.parse(readFileSync(path.join(here, '../expressions.json'), 'utf8'));
const only = process.env.ONLY;
let sink = 0;

/** Median ns/op over `samples`, each about `targetMs` long, after a warm-up for the JIT. */
function bench(fn, targetMs = 60, samples = 9) {
  const run = (n) => { const t = process.hrtime.bigint(); for (let i = 0; i < n; i++) fn(); return Number(process.hrtime.bigint() - t); };
  let n = 1, dt;
  for (;;) { dt = run(n) / 1e6; if (dt >= targetMs / 4) break; n *= 2; }
  n = Math.max(1, Math.floor(n * targetMs / Math.max(dt, 0.001)));
  run(n); run(n); // warm-up
  const res = [];
  for (let s = 0; s < samples; s++) res.push(run(n) / n);
  res.sort((a, b) => a - b);
  return res[Math.floor(samples / 2)];
}

const lexer = new Lexer();
const out = { impl: 'typescript-expression-language', node: process.version, v8: process.versions.v8, results: {} };

for (const c of doc.expressions) {
  if (only && c.id !== only) continue;
  const { expr, vars } = c;
  const names = Object.keys(vars);
  const el = new ExpressionLanguage();
  const parsed = el.parse(expr, names);
  const fns = el.functions;
  const parser = new Parser(fns);
  const r = {};
  r.lex = bench(() => { sink += lexer.tokenize(expr).position ?? 1; });
  r.lex_parse = bench(() => { parser.parse(lexer.tokenize(expr), names); sink++; });
  r.cold = bench(() => { new ExpressionLanguage().parse(expr, names); sink++; });
  r.cached = bench(() => { el.parse(expr, names); sink++; });
  r.node = bench(() => { parsed.getNodes().evaluate(fns, vars); sink++; });
  r.evaluate = bench(() => { el.evaluate(expr, vars); sink++; });
  // plain JS: the port's own compile() output, turned into a function once
  try {
    const code = el.compile(expr, names);
    const f = new Function(...names, `return ${code};`);
    const args = names.map((n) => vars[n]);
    f(...args);
    r.plain_js = bench(() => { sink += f(...args) ? 1 : 0; });
  } catch (e) { r.plain_js = null; }
  out.results[c.id] = Object.fromEntries(Object.entries(r).map(([k, v]) => [k, v === null ? null : Math.round(v * 10) / 10]));
  console.error(`${c.id.padEnd(14)} lex_parse ${r.lex_parse.toFixed(0).padStart(9)} ns  cached ${r.cached.toFixed(0).padStart(8)}  node ${r.node.toFixed(0).padStart(8)}  evaluate ${r.evaluate.toFixed(0).padStart(8)}  plain ${r.plain_js?.toFixed(1)}`);
}
if (sink === Infinity) console.log(sink);
const json = JSON.stringify(out, null, 2);
if (process.argv[2]) writeFileSync(process.argv[2], json + '\n'); else console.log(json);

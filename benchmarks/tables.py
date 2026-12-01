#!/usr/bin/env python3
"""Prints the markdown tables of RESULTS.md from benchmarks/results/*.json.

    python3 benchmarks/tables.py > /tmp/tables.md
"""
import json
import os
os.chdir(os.path.dirname(os.path.abspath(__file__)))
d=json.load(open("results/rust-criterion.json"))
php=json.load(open("results/php.json"))["results"]
node=json.load(open("results/node.json"))["results"]
g=lambda k:d[k]["median_ns"]
ids=[k.split('/')[-1] for k in d if k.startswith("lexer/php/")]
order=[x["id"] for x in json.load(open("expressions.json"))["expressions"]]
def f(x):
    if x is None: return "n/a"
    if x>=10000: return f"{x/1000:.1f} µs"
    if x>=1000: return f"{x/1000:.2f} µs"
    if x>=100: return f"{x:.0f} ns"
    return f"{x:.1f} ns"
print("### T1 stages (PHP dialect)\n")
print("| expression | bytes | lex | MB/s | parse (tokens) | lex+parse | cold (fresh runtime) | cached parse | `Node::evaluate` | `evaluate(&str)` | str / node |")
print("|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|")
for i in order:
    b=d[f"lexer/php/{i}"]["throughput"]["Bytes"]
    lx=g(f"lexer/php/{i}")
    n=g(f"evaluate/layers/php/{i}/node"); s=g(f"evaluate/layers/php/{i}/str")
    print(f"| {i} | {b} | {f(lx)} | {b/lx*1000:.0f} | {f(g(f'parser/parse_tokens/{i}'))} | {f(g(f'parser/lex_parse/{i}'))} | {f(g(f'parser/cold/{i}'))} | {f(g(f'parser/cached/{i}/php'))} | {f(n)} | {f(s)} | {s/n:.1f}x |")
print("\n### T2 layers, both dialects\n")
print("| expression | php node | php nodes | php parsed | php str | js node | js nodes | js parsed | js str |")
print("|---|--:|--:|--:|--:|--:|--:|--:|--:|")
for i in order:
    r=[f(g(f"evaluate/layers/{x}/{i}/{y}")) for x in("php","js") for y in("node","nodes","parsed","str")]
    print(f"| {i} | "+" | ".join(r)+" |")
print("\n### T3 cross-implementation (median ns/op)\n")
print("PHP dialect, Rust vs Symfony (PHP 8.5, no JIT):\n")
print("| expression | Rust lex+parse | Symfony lex+parse | Rust cached parse | Symfony cached parse | Rust node eval | Symfony node eval | Rust `evaluate(&str)` | Symfony `evaluate` |")
print("|---|--:|--:|--:|--:|--:|--:|--:|--:|")
for i in order:
    p=php[i]
    row=[f(g(f"parser/lex_parse/{i}")),f(p["lex_parse"]),f(g(f"parser/cached/{i}/php")),f(p["cached"]),f(g(f"evaluate/layers/php/{i}/node")),f(p["node"]),f(g(f"evaluate/layers/php/{i}/str")),f(p["evaluate"])]
    print(f"| {i} | "+" | ".join(row)+" |")
print("\nJS dialect, Rust vs the TypeScript port (Node 24, V8 warmed up); `plain JS` is the port's compile() output as a function:\n")
print("| expression | Rust cached parse | TS cached parse | Rust node eval | TS node eval | Rust `evaluate(&str)` | TS `evaluate` | plain JS |")
print("|---|--:|--:|--:|--:|--:|--:|--:|")
for i in order:
    n=node[i]
    row=[f(g(f"parser/cached/{i}/js")),f(n["cached"]),f(g(f"evaluate/layers/js/{i}/node")),f(n["node"]),f(g(f"evaluate/layers/js/{i}/str")),f(n["evaluate"]),f(n.get("plain_js"))]
    print(f"| {i} | "+" | ".join(row)+" |")
print("\n### T4 M2 breakdown of the cache-hit path (`parser/key_breakdown`)\n")
print("| expression | names Vec | clone+sort | format key | **rawurlencode** | cache get | sum | measured cached parse | rawurlencode share |")
print("|---|--:|--:|--:|--:|--:|--:|--:|--:|")
for i in ["arith_small","rule_complex","large_sum"]:
    v=[g(f"parser/key_breakdown/{i}/{k}") for k in ("1_names_vec","2_clone_sort","3_format_key","4_rawurlencode","5_cache_get")]
    tot=sum(v[1:])
    print(f"| {i} | {f(v[0])} | {f(v[1])} | {f(v[2])} | {f(v[3])} | {f(v[4])} | {f(tot)} | {f(g(f'parser/cached/{i}/php'))} | {v[3]/tot*100:.0f}% |")
print("\n### T5 other groups\n")
groups=["parser/runtime_init","parser/cached_by_variable_count","parser/cached_by_cache_size","evaluate/by_variable_count","evaluate/limits","evaluate/arrays","evaluate/objects","evaluate/functions","evaluate/variable_clone","lexer/scaling","lexer/dialects","concurrency"]
for gr in groups:
    print(f"\n`{gr}`\n\n| benchmark | median |\n|---|--:|")
    for k in d:
        if k.startswith(gr+"/"):
            print(f"| {k[len(gr)+1:]} | {f(g(k))} |")
print("\n### T6 compile (PHP vs JS output), median\n")
print("| expression | php: Compiler | php: `compile()` | js: Compiler | js: `compile()` |")
print("|---|--:|--:|--:|--:|")
for i in order:
    print(f"| {i} | "+" | ".join(f(g(f"compile/{x}/{i}/{y}")) for x in ("php","js") for y in ("compiler","end_to_end"))+" |")

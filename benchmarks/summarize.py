#!/usr/bin/env python3
"""Collects the Criterion results of target/criterion into one JSON file.

    python3 benchmarks/summarize.py [target/criterion] > benchmarks/results/rust-criterion.json

Each entry: full benchmark id -> {median_ns, low_ns, high_ns, throughput}.
(median_ns is the median point estimate; low/high are its 95% confidence interval.)
"""
import json
import os
import sys

root = sys.argv[1] if len(sys.argv) > 1 else "target/criterion"
out = {}
for dirpath, _dirs, files in os.walk(root):
    if os.path.basename(dirpath) != "new" or "benchmark.json" not in files:
        continue
    with open(os.path.join(dirpath, "benchmark.json")) as f:
        meta = json.load(f)
    with open(os.path.join(dirpath, "estimates.json")) as f:
        est = json.load(f)["median"]
    out[meta["full_id"]] = {
        "median_ns": round(est["point_estimate"], 3),
        "low_ns": round(est["confidence_interval"]["lower_bound"], 3),
        "high_ns": round(est["confidence_interval"]["upper_bound"], 3),
        "throughput": meta.get("throughput"),
    }
json.dump(dict(sorted(out.items())), sys.stdout, indent=1)
print()

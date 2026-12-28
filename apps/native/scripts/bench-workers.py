#!/usr/bin/env python3
"""Compare serial, equal-count and load-balanced frame preparation in fresh processes."""

import argparse
import csv
import json
import os
from pathlib import Path
import re
import statistics
import subprocess


def build():
    output = subprocess.check_output([
        "cargo", "test", "--locked", "--release", "--lib", "-p", "sheet-render", "--no-run",
        "--message-format=json-render-diagnostics",
    ])
    exe, = [item["executable"] for item in map(json.loads, output.splitlines()) if item.get("executable")]
    return Path(exe)


def measure(binary, count, skew, threads, equal, log):
    env = {k: v for k, v in os.environ.items() if not k.startswith("SHEET_BENCH_")}
    env["SHEET_BENCH_SAMPLES"] = str(count)
    if skew:
        env["SHEET_BENCH_SKEWED"] = "1"
    if equal:
        env["SHEET_BENCH_EQUAL_BATCHES"] = "1"
    if threads == "background":
        env["SHEET_BENCH_BACKGROUND"] = "1"
    elif threads != "foreground":
        env["SHEET_BENCH_FRAME_THREADS"] = threads
    with log.open("w") as out:
        subprocess.run([binary, "--exact", "--ignored", "--nocapture", "--test-threads=1", "tests::frame_pipeline"],
                       env=env, stdout=out, stderr=subprocess.STDOUT, check=True, timeout=600)
    text = log.read_text()
    width, = re.findall(r"frame workers: (\d+),", text)
    metrics = re.findall(r"^(prepare|through_view),(\d+),(\d+),(\d+)$", text, re.M)
    if len(metrics) != 2 or "1 passed; 0 failed" not in text:
        raise ValueError(f"Incomplete frame pipeline results in {log}")
    for metric, median, p95, nodes in metrics:
        yield dict(workers=int(width), metric=metric, nodes=int(nodes), median_us=int(median), p95_us=int(p95))


def write(path, rows):
    with path.open("w", newline="") as out:
        writer = csv.DictWriter(out, fieldnames=rows[0], lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--binary", type=Path, help="already built release sheet-render test binary")
    parser.add_argument("--rounds", type=int, default=4)
    parser.add_argument("--samples", type=int, default=32)
    parser.add_argument("--threads", nargs="+", default=["1", "2", "4", "8", "foreground", "background"])
    args = parser.parse_args()
    if args.rounds < 1 or not 1 <= args.samples <= 1000:
        parser.error("use at least one round and 1–1,000 samples")
    for width in args.threads:
        if width not in ("foreground", "background") and (not width.isdecimal() or not 1 <= int(width) <= 1024):
            parser.error("use positive thread counts or foreground/background")
    if len(set(args.threads)) != len(args.threads):
        parser.error("list each worker count once")
    args.output.mkdir(parents=True)
    binary = (args.binary or build()).resolve()
    results = []
    for n in range(1, args.rounds + 1):
        for skew in (False, True):
            shape = "clustered" if skew else "uniform"
            for i, width in enumerate(args.threads):
                order = (True, False) if (n + i + skew) % 2 else (False, True)
                for equal in ((False,) if width == "1" else order):
                    method = "serial" if width == "1" else ("equal" if equal else "balanced")
                    name = f"{n}-{shape}-{width}-{method}"
                    print(name, flush=True)
                    for row in measure(binary, args.samples, skew, width, equal, args.output / f"{name}.log"):
                        results.append(dict(round=n, shape=shape, requested=width, method=method, **row))
                    write(args.output / "rounds.csv", results)
    summary = []
    groups = {}
    for row in results:
        key = tuple((k, v) for k, v in row.items() if k not in ("round", "median_us", "p95_us"))
        groups.setdefault(key, []).append(row)
    for key, rows in groups.items():
        if len(rows) != args.rounds:
            raise ValueError(f"Worker count or fixture changed across runs for {key}")
        summary.append(dict(key, **{k: statistics.median(r[k] for r in rows) for k in ("median_us", "p95_us")}))
    write(args.output / "summary.csv", summary)


if __name__ == "__main__":
    main()

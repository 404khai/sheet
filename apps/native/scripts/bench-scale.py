#!/usr/bin/env python3
"""Compare release builds on the same throwaway 100,000-frame catalogs.

Run from apps/native. See docs/performance.md for the workload definitions.
The test logs, per-process resource use and per-round quantiles stay in output.
"""

import argparse
from contextlib import contextmanager
import csv
import json
import math
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import sys
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
BASE = "5a932eec37fa256db95a95ee616c78e72318ad8f"
CASES = ("catalog", "tabs", "canvas", "project", "mcp")
VERSIONS = ("base", "head")


def build(source, dest, executable, motion):
    dest.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, CARGO_TARGET_DIR=str(dest / "target"))
    # Separate target directories prevent a fresh binary from accidentally
    # linking a stale path dependency from the other checkout.
    packages = ["-p", "sheet"]
    if motion:
        # Also support bench-native.py's Play and concurrent MCP test.
        packages.extend(["-p", "sheet-server"])
    output = subprocess.check_output([
        "cargo", "test", "--locked", "--release", "--lib", *packages, "--no-run",
        "--message-format=json-render-diagnostics",
    ], cwd=source, env=env)
    tests = {item["target"]["name"]: item["executable"]
             for item in map(json.loads, output.splitlines()) if item.get("executable")}
    shutil.copy2(tests["sheet"], dest / "sheet-test")
    if motion:
        shutil.copy2(tests["sheet_server"], dest / "sheet_server-test")
    if executable:
        subprocess.run(["cargo", "build", "--locked", "--release", "-p", "sheet", "-p", "sheet-server"], cwd=source, env=env, check=True)
        shutil.copy2(dest / "target/release/sheet", dest / "sheet")
        shutil.copy2(dest / "target/release/sheet-mcp", dest / "sheet-mcp")
    if motion:
        subprocess.run(["cargo", "build", "--locked", "--release", "-p", "sheet", "--features", "sheet/tooling"],
                       cwd=source, env=env, check=True)
        shutil.copy2(dest / "target/release/sheet", dest / "sheet-tooling")


def build_pair(folder, executable, motion):
    with tempfile.TemporaryDirectory() as work:
        with tempfile.TemporaryFile() as archive:
            subprocess.run(["git", "archive", BASE, "apps/native", "skills", "extensions"],
                           cwd=ROOT.parents[1], stdout=archive, check=True)
            archive.seek(0)
            subprocess.run(["tar", "-xf", "-"], cwd=work, stdin=archive, check=True)
        base = Path(work) / "apps/native"
        fixture = Path("apps/sheet/src/benchmarks/scale.rs")
        (base / fixture).parent.mkdir(exist_ok=True)
        shutil.copy2(ROOT / fixture, base / fixture)
        with (base / fixture).parent.with_suffix(".rs").open("a") as entry:
            entry.write("\nmod scale;\n")
        build(base, folder / "base", executable, motion)
    build(ROOT, folder / "head", executable, motion)


def command(args, data):
    # On Linux a direct vfork/exec child can inherit the Python driver's
    # memory high-water mark. GNU time measures its own fresh child instead.
    if sys.platform.startswith("linux"):
        return ["/usr/bin/time", "-f", "%M", "-o", data / "peak-kib", *args]
    return args


@contextmanager
def sample_process(proc, start):
    """Keep anonymous RSS and active CPU separate from the OS peak RSS."""
    record = dict(sampled_anon_mib="", peak_1s_cpu_pct="")
    if not sys.platform.startswith("linux"):
        yield record
        return
    done = threading.Event()

    def observe():
        # GNU time launches one child. Leave wait4 to the main thread.
        children = Path(f"/proc/{proc.pid}/task/{proc.pid}/children")
        previous, ticks = start, 0
        hz = os.sysconf("SC_CLK_TCK")
        app = None
        try:
            while not done.wait(0.05):
                if app is None:
                    pids = children.read_text().split()
                    if len(pids) != 1:
                        continue
                    app = Path("/proc") / pids[0]
                for line in (app / "status").read_text().splitlines():
                    if line.startswith("RssAnon:"):
                        record["sampled_anon_mib"] = max(record["sampled_anon_mib"] or 0, int(line.split()[1]) / 1024)
                        break
                if time.perf_counter() - previous >= 1:
                    # Fields 14 and 15 follow the PID and parenthesized comm.
                    fields = (app / "stat").read_bytes().rsplit(b")", 1)[-1].split()
                    total = int(fields[11]) + int(fields[12])
                    now = time.perf_counter()
                    percent = 100 * (total - ticks) / hz / (now - previous)
                    record["peak_1s_cpu_pct"] = max(record["peak_1s_cpu_pct"] or 0, percent)
                    previous, ticks = now, total
        except (OSError, ValueError, IndexError):
            # The process can exit between reads, or procfs may be restricted.
            return

    monitor = threading.Thread(target=observe)
    monitor.start()
    try:
        yield record
    finally:
        done.set()
        monitor.join()


def measure(proc, start, data):
    _, status, usage = os.wait4(proc.pid, 0)
    proc.returncode = os.waitstatus_to_exitcode(status)
    wall = time.perf_counter() - start
    cpu = usage.ru_utime + usage.ru_stime
    if sys.platform.startswith("linux"):
        rss = int((data / "peak-kib").read_text().splitlines()[-1]) / 1024
    else:
        rss = usage.ru_maxrss / (1024 ** 2 if sys.platform == "darwin" else 1024)
    return dict(wall_s=wall, cpu_s=cpu, mean_cpu_pct=100 * cpu / wall, peak_rss_mib=rss)


def mcp(binary, data, log, samples):
    """Time stdio round trips including serialization, with the layout miss separate."""
    # Same deterministic identifiers as the Rust seed. Do not warm the
    # document or allocate the entire root list before a cold request.
    design = f"design_{0:032x}"

    def frame(index):
        key = ((index + 1) * 0x9E3779B97F4A7C15_D1B54A32D192ED03) % (1 << 128)
        return f"element_{key:032x}"

    env = dict(os.environ, SHEET_DATA_DIR=str(data), SHEET_SQLITE_PATH=str(data / "sheet.db"))
    start = time.perf_counter()
    with log.open("w") as out, subprocess.Popen(command([binary, "mcp", "--stdio"], data), stdin=subprocess.PIPE,
                                               stdout=subprocess.PIPE, text=True, env=env) as proc, sample_process(proc, start) as sampled:
        def rpc(num, method, params):
            request = json.dumps(dict(jsonrpc="2.0", id=num, method=method, params=params))
            issued = time.perf_counter_ns()
            print(request, file=proc.stdin, flush=True)
            line = proc.stdout.readline()
            elapsed = time.perf_counter_ns() - issued
            reply = json.loads(line)
            if reply.get("id") != num or "error" in reply or reply["result"].get("isError"):
                raise RuntimeError(reply)
            return elapsed, reply["result"]

        try:
            rpc(1, "initialize", dict(protocolVersion="2025-03-26", capabilities={},
                                      clientInfo=dict(name="Scale Benchmark", version="1")))
            for i in range(2 * samples + 1):
                count = 1 if not i or i % 2 else 20
                indices = [(i * 104729 + 50000 + 617 * j) % 100_000 for j in range(count)]
                ids = [frame(j) for j in indices]
                arguments = dict(op="getComputedStyles", designId=design, nodeIds=ids, includeSources=True)
                ns, result = rpc(i + 2, "tools/call", dict(name="inspect", arguments=arguments))
                payload = json.loads(result["content"][0]["text"])
                if payload["revision"] != 1 or payload["nodes"].keys() != set(ids):
                    raise ValueError("Unexpected revision or node set")
                for key, j in zip(ids, indices):
                    node = payload["nodes"][key]
                    if (node["box"] != [j % 400 * 440, j // 400 * 360, 400, 320]
                            or node["styles"]["width"] != "400px" or node["sources"]["width"]["nodeId"] != key):
                        raise ValueError(f"Incorrect geometry or width source for {key}")
                action = f"read_{count}" if i else "cold_read"
                print(f"scale,{action},{ns},", file=out)
        finally:
            proc.stdin.close()
        resources = measure(proc, start, data)
        if proc.returncode:
            raise RuntimeError(f"MCP exited with {proc.returncode}")
    return dict(**resources, **sampled)


def run(build, case, data, log, samples):
    if case == "mcp":
        return mcp(build / "sheet", data, log, samples)
    args = [build / "sheet-test", "--test-threads=1", "--ignored", "--exact", "--nocapture", f"benchmarks::scale::{case}"]
    env = dict(os.environ, SHEET_SCALE_DIR=str(data), SHEET_BENCH_SAMPLES=str(samples))
    start = time.perf_counter()
    with log.open("w") as out, subprocess.Popen(command(args, data), stdout=out, stderr=subprocess.STDOUT, env=env) as proc:
        with sample_process(proc, start) as sampled:
            resources = measure(proc, start, data)
    if proc.returncode or "1 passed; 0 failed" not in log.read_text():
        raise RuntimeError(f"{case} failed, see {log}")
    return dict(**resources, **sampled)


def rows(log, case, samples):
    values = {}
    for line in log.read_text().splitlines():
        # libtest prefixes the first print with the test name.
        if "scale," not in line:
            continue
        key, action, frame = line.split("scale,", 1)[1].split(",")
        values.setdefault(key, []).append(int(action))
        if frame:
            values.setdefault(key + "_through_frame", []).append(int(frame))
    required = {
        "catalog": ("refresh", "palette"),
        "tabs": ("open", "switch"),
        "canvas": ("open_canvas", "context_hit", "select", "next_frame", "begin_move", "pan"),
        "project": ("mirror", "scan", "sync_edit"),
        "mcp": ("cold_read", "read_1", "read_20"),
    }
    expected = set(required[case])
    expected.update(key + "_through_frame" for key in required[case]
                    if case not in ("mcp", "project") and key not in ("context_hit", "begin_move"))
    if expected != values.keys():
        raise ValueError(f"Unexpected actions in {log}: {values.keys()}")
    for key, times in values.items():
        name = key.removesuffix("_through_frame")
        count = {"open": 1000, "mirror": 1, "scan": 1, "open_canvas": 1, "cold_read": 1}.get(name, samples)
        if count != len(times):
            raise ValueError(f"Expected {count} {key} samples in {log}, got {len(times)}")
        times.sort()
        yield dict(action=key, samples=count, median_us=statistics.median(times) / 1000,
                   p95_us=times[math.ceil(0.95 * count) - 1] / 1000, max_us=times[-1] / 1000)


def write_csv(path, records):
    with path.open("w", newline="") as out:
        writer = csv.DictWriter(out, fieldnames=records[0], lineterminator="\n")
        writer.writeheader()
        writer.writerows(records)


def summary(records):
    """Give each run equal weight, even for the short startup actions."""
    for case, action in dict.fromkeys((r["case"], r["action"]) for r in records):
        group = [r for r in records if (r["case"], r["action"]) == (case, action)]
        row = dict(case=case, action=action, samples_per_run=group[0]["samples"])
        for tag in VERSIONS:
            runs = [r for r in group if r["version"] == tag]
            for metric in ("median_us", "p95_us", "max_us"):
                reduce = max if metric == "max_us" else statistics.median
                row[f"{tag}_{metric}"] = reduce(r[metric] for r in runs)
        if row["head_median_us"]:
            row["speedup"] = round(row["base_median_us"] / row["head_median_us"], 3)
        else:
            row["speedup"] = ""
        yield row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("builds", type=Path, help="directory containing base/ and head/ binaries")
    parser.add_argument("output", type=Path, help="new directory for logs and CSVs")
    parser.add_argument("--build", action="store_true", help=f"build {BASE[:8]} and this checkout first")
    parser.add_argument("--rounds", default=3, type=int)
    parser.add_argument("--samples", default=32, type=int)
    parser.add_argument("--only", choices=CASES, nargs="+", default=CASES)
    parser.add_argument("--desktop", action="store_true", help="also measure Linux windows under isolated Xvfb")
    parser.add_argument("--motion", action="store_true", help="build tooling and compare stills and replay frames")
    args = parser.parse_args()
    if not 1 <= args.samples <= 1000 or args.rounds < 1:
        parser.error("use 1–1,000 samples and at least one round")
    if sys.platform.startswith("linux") and not Path("/usr/bin/time").is_file():
        parser.error("install GNU time for Linux peak RSS measurements")
    if not hasattr(os, "wait4") or (args.desktop and not sys.platform.startswith("linux")):
        parser.error("use Linux or macOS for wait4, Linux for --desktop")
    builds, output = args.builds.resolve(), args.output.resolve()
    output.mkdir(parents=True)
    if args.build:
        build_pair(builds, args.desktop or "mcp" in args.only, args.motion)
    processes, timings = [], []
    with tempfile.TemporaryDirectory() as generated:
        seed = Path(generated)
        run(builds / "base", "seed", seed, output / "seed.log", 1)
        for n in range(1, args.rounds + 1):
            for i, case in enumerate(args.only):
                inputs = seed / ("canvas" if case in ("canvas", "mcp") else "library")
                for version in (VERSIONS if (n + i) % 2 else VERSIONS[::-1]):
                    prefix = dict(round=n, case=case, version=version)
                    log = output / f"{n}-{version}-{case}.log"
                    with tempfile.TemporaryDirectory() as folder:
                        data = Path(folder)
                        shutil.copyfile(inputs / "sheet.db", data / "sheet.db")
                        resources = run(builds / version, case, data, log, args.samples)
                    processes.append(dict(**prefix, **resources))
                    timings.extend(dict(**prefix, **row) for row in rows(log, case, args.samples))
                    write_csv(output / "processes.csv", processes)
                    write_csv(output / "timings.csv", timings)
                    print(n, version, case, resources, flush=True)
        write_csv(output / "summary.csv", list(summary(timings)))
        if args.motion:
            subprocess.run([sys.executable, str(ROOT / "scripts/check-scale-motion.py"),
                            builds, output / "visuals"], check=True)
        if args.desktop:
            subprocess.run([sys.executable, str(ROOT / "scripts/bench-scale-linux.py"),
                            builds, seed / "library", output, str(args.rounds)], check=True)


if __name__ == "__main__":
    main()

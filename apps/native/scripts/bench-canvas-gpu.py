"""Benchmark a visible macOS Sheet window built with tooling,rune/frame-profile.

Each scenario prints one JSON line; --output also saves the results as a JSON
array. CPU is a percentage of one core, and Metal submission-to-completion
latency includes queueing and reporting time, not just GPU execution.
"""

import argparse
import base64
from bisect import bisect_left
from collections import Counter, defaultdict
from contextlib import closing
import ctypes
import json
import math
import os
from pathlib import Path
import re
import sqlite3
import statistics
import struct
import subprocess
import sys
import tempfile
import time
import xml.etree.ElementTree as ET
import zlib


SCENARIOS = ("stock-pan-zoom", "dense-pan-zoom", "live-shaders-idle",
             "static-shaders-idle", "images-pan-zoom", "effects-pan-zoom", "hover-move")
STAGES = ("acquire", "build", "upload", "encode", "submit", "present", "total")
NS = 1_000_000_000
SUBMISSIONS = "metal-application-command-buffer-submissions"
COMPLETIONS = "metal-command-buffer-completed"


def tool(binary, env, method, **arguments):
    requests = [
        ("initialize", {"clientInfo": {"name": "Canvas Bench", "version": "1.0"},
                        "protocolVersion": "2025-03-26", "capabilities": {}}),
        ("tools/call", {"name": method, "arguments": arguments}),
    ]
    data = "".join(json.dumps(dict(jsonrpc="2.0", id=i, method=m, params=p)) + "\n"
                   for i, (m, p) in enumerate(requests, 1))
    run = subprocess.run([binary, "mcp", "--stdio"], input=data, text=True,
                         stdout=subprocess.PIPE, env=env, check=True, timeout=60)
    response = next((r for line in run.stdout.splitlines() if (r := json.loads(line)).get("id") == 2), {})
    result = response.get("result", {})
    if "content" not in result or result.get("isError"):
        message = (result.get("content") or [{}])[0].get("text", response.get("error"))
        raise RuntimeError(f"{method} failed: {message}")
    return json.loads(result["content"][0]["text"])


def png(index):
    def chunk(tag, payload):
        return (struct.pack(">I", len(payload)) + tag + payload
                + struct.pack(">I", zlib.crc32(tag + payload)))

    side = 512
    raw = b"".join(b"\0" + bytes(v for x in range(side)
                                for v in ((x + index * 37) % 256, y % 256, (x ^ y) % 256))
                   for y in range(side))
    image = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", side, side, 8, 2, 0, 0, 0))
             + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))
    return base64.b64encode(image).decode("ascii")


def fixture(scenario):
    if scenario in ("stock-pan-zoom", "hover-move"):
        html = """<style>main{display:grid;grid-template-columns:repeat(3,1fr);gap:8px;padding:18px;
        background:#f1f5ff;border-radius:12px;overflow:hidden;box-shadow:0 3px 8px #0002}
        article{background:#fff;padding:8px;border:1px solid #d3e0e5;border-radius:8px}
        h2{color:#192945;font-size:17px;margin:0}p{font-size:13px;color:#486879;margin:3px 0}
        span{padding:1px 2px;color:#245ac3;font-weight:600;background:#edf3fa}</style>"""
        for i in range(12):
            html += f"<main style='position:absolute;left:{i%4*820}px;top:{i//4*670}px;width:790px;height:640px'>"
            for j in range(18):
                extra = " style='background:linear-gradient(90deg,#ffeded,#ffe8de)'" if j % 7 == 0 else ""
                html += (f"<article{extra}><h2>Project {i} · {j:02d}</h2><p>Inventory "
                         f"<span>{7+j} units</span> remaining · आर्ट {i+j}</p></article>")
            html += "</main>"
        return html, 12

    dense = scenario == "dense-pan-zoom"
    effects = scenario == "effects-pan-zoom"
    images = effects or scenario == "images-pan-zoom"
    count, columns = (36, 6) if dense else (6, 3)
    html = """<style>main{position:absolute;width:360px;height:230px;background:#d8e4f8;overflow:hidden}
    h2{margin:8px;font-size:18px} article{background:#fff8;padding:4px;font-size:12px}
    aside{position:absolute;top:35px;left:24px;width:305px;height:172px;background:#ffffff80}</style>"""
    for i in range(count):
        html += f"<main style='left:{i%columns*380}px;top:{i//columns*250}px'><h2>Canvas card {i}</h2>"
        if images:
            html += f'<img style="width:360px;height:205px;object-fit:cover" src="data:image/png;base64,{png(i)}">'
            shadow = " style='box-shadow:0 10px 24px #0007;backdrop-filter:blur(16px)'" if effects else ""
            blur = " style='filter:blur(4px)'" if effects else ""
            html += f"<aside{shadow}><p{blur}>Artwork and glass overlay {i}</p></aside>"
        else:
            html += "".join(f"<article>Row {j} <span>text · नमस्ते</span></article>"
                            for j in range(24 if dense else 6))
        html += "</main>"
    return html, count


def seed(binary, env, scenario):
    design = tool(binary, env, "createDesign", name=scenario)["id"]
    html, frames = fixture(scenario)
    result = tool(binary, env, "writeHtml", designId=design, html=html)
    if len(result["rootIds"]) != frames:
        raise RuntimeError(f"Expected {frames} independent frames")
    if scenario.endswith("-shaders-idle"):
        params = {"speed": 0} if scenario == "static-shaders-idle" else {}
        for i in range(4):
            tool(binary, env, "insertShader", designId=design, shader="mesh-gradient",
                 width=300, height=200, left=i % 3 * 380 + 30, top=i // 3 * 250 + 25,
                 params=params)
    return design


def replay(scenario, start, cycles):
    if scenario.endswith("-idle"):
        return []
    events = []
    for cycle in range(cycles):
        for i in range(720):
            t = start + cycle * 6 + i / 120
            if scenario == "hover-move":
                event = dict(t=t, type="move", x=680 + 350 * math.sin(i / 60),
                             y=360 + 190 * math.sin(i / 107))
            elif i < 360:
                event = dict(t=t, type="wheel", x=685, y=347,
                             dx=3 * math.cos(i / 25), dy=2 * math.sin(i / 13))
            else:
                event = dict(t=t, type="magnify", x=685, y=347, delta=.009 if i < 540 else 1 / 1.009 - 1)
            events.append(event)
    return events


class ProcessMeter:
    def __init__(self):
        system = ctypes.CDLL("/usr/lib/libSystem.B.dylib")
        self.clock = system.mach_absolute_time
        self.clock.restype = ctypes.c_uint64
        timebase = (ctypes.c_uint32 * 2)()
        system.mach_timebase_info(ctypes.byref(timebase))
        self.numer, self.denom = timebase
        self.proc = ctypes.CDLL("/usr/lib/libproc.dylib", use_errno=True)

    def ns(self, ticks):
        return ticks * self.numer // self.denom

    def now(self):
        return self.ns(self.clock())

    def wait_until(self, deadline):
        time.sleep(max(0, (deadline - self.now()) / NS))

    def sample(self, pid):
        stamp = self.now()
        info = (ctypes.c_uint64 * 12)()
        if self.proc.proc_pid_rusage(pid, 0, ctypes.byref(info)) != 0:
            raise OSError(ctypes.get_errno(), "Could not read Sheet's rusage_info_v0")
        return stamp, self.ns(info[2] + info[3]), info[8] / 1024**2

    def interval(self, pid, start, seconds):
        samples = []
        for i in range(seconds + 1):
            self.wait_until(start + i * NS)
            samples.append(self.sample(pid))
        first, last = samples[0], samples[-1]
        elapsed = last[0] - first[0]
        return first[0], last[0], dict(seconds=round(elapsed / NS, 4),
                                     cpu_pct=round(100 * (last[1] - first[1]) / elapsed, 4),
                                     median_rss_mib=round(statistics.median(s[2] for s in samples), 3))


def percentiles(values):
    values = sorted(values)
    if not values:
        return None
    return dict(median=round(statistics.median(values), 4),
                p95=round(values[math.ceil(.95 * len(values)) - 1], 4))


def summarize(rows, interval, metal_rows=None):
    start, end, usage = interval
    frames = [r for r in rows if start <= r["t"] < end]
    full = [r for r in frames if r["damage"] is None]
    drawables = {tuple(r["drawable"]["size"]) for r in frames if r.get("drawable")}
    result = dict(usage, frames=len(frames), full_redraws=len(full),
                partial_redraws=len(frames) - len(full), drawable_sizes=sorted(drawables),
                damage_reasons=dict(Counter(r["whole"] or "unspecified" for r in full)),
                redraw_reasons=dict(Counter(reason for r in frames for reason in r["why"])),
                stage_ms={stage: percentiles(r[stage] / 1e6 for r in frames if r[stage] is not None)
                          for stage in STAGES})
    if metal_rows is not None:
        buffers = [r for r in metal_rows if start <= r["t"] < end]
        timed = [r["gpu_exec_ns"] / 1e6 for r in buffers if r["gpu_exec_ns"] is not None]
        result.update(metal_submissions=len(buffers), metal_timed_submissions=len(timed),
                      gpu_exec_ms_per_buffer=percentiles(timed),
                      gpu_exec_ms_per_frame=sum(timed) / len(frames)
                      if frames and len(timed) == len(buffers) else None)
    return result


def xctrace(*args):
    run = subprocess.run(["xcrun", "xctrace", *args], stdout=subprocess.PIPE,
                         stderr=subprocess.STDOUT, text=True, timeout=60)
    if run.returncode:
        raise RuntimeError(f"xctrace {args[0]} failed: {run.stdout.strip()}")


def metal_summary(toc, data, pid, base, replay_span=None):
    tables = toc.findall("./run/data/table")
    schemas = [table.get("schema") for table in tables]
    nodes = {}
    for node in data.findall("node"):
        match = re.search(r"/table\[(\d+)\]$", node.get("xpath", ""))
        if match:
            nodes[schemas[int(match[1]) - 1]] = node
    if not {SUBMISSIONS, COMPLETIONS, "time-info"} <= nodes.keys():
        raise RuntimeError("Metal trace did not export the command-buffer tables and trace clock")

    ids = {element.get("id"): element for element in data.iter() if element.get("id")}

    def resolve(element):
        if element is not None and element.get("ref"):
            return ids[element.get("ref")]
        return element

    def number(row, field):
        element = resolve(row.find(field))
        return int(element.text) if element is not None and element.text is not None else None

    clock = nodes["time-info"].find("row")
    numer, denom = (int(resolve(field).text)
                    for field in resolve(clock.find("mach-timebase-info")).findall("mach-timebase-info-field"))
    offset = (number(clock, "mach-absolute-time") * numer // denom - base) / NS
    seconds = float(toc.findtext("./run/info/summary/duration"))
    if replay_span and not (replay_span[0] <= offset and offset + seconds <= replay_span[1]):
        raise RuntimeError("The active Metal capture did not fit inside the scripted replay")

    completed = defaultdict(list)
    for row in nodes[COMPLETIONS].findall("row"):
        completed[number(row, "metal-command-buffer-id")].append(number(row, "start-time"))
    completed = {key: sorted(t for t in times if t is not None) for key, times in completed.items()}
    count = 0
    latencies = []
    by_thread = Counter()
    for row in nodes[SUBMISSIONS].findall("row"):
        process = resolve(row.find("process"))
        if process is None or number(process, "pid") != pid:
            continue
        count += 1
        thread = resolve(row.find("thread"))
        by_thread[thread.get("fmt", "unknown") if thread is not None else "unknown"] += 1
        start = number(row, "start-time")
        command = number(row, "metal-command-buffer-id")
        if command is not None and start is not None:
            ends = completed.get(command, ())
            i = bisect_left(ends, start)
            if i < len(ends):
                latencies.append((ends[i] - start) / 1e6)
    return dict(seconds=seconds, start_seconds_after_first_frame=round(offset, 4),
                submissions=count, submissions_by_thread=dict(by_thread),
                matched_completions=len(latencies), submit_to_completion_ms=percentiles(latencies))


def capture_metal(path, pid):
    xctrace("record", "--template", "Metal System Trace", "--time-limit", "5s",
            "--attach", str(pid), "--output", path, "--no-prompt")


def export_metal(path, pid, base, replay_span):
    toc = path.with_suffix(".toc.xml")
    data = path.with_suffix(".xml")
    xctrace("export", "--input", path, "--toc", "--output", toc)
    query = ('/trace-toc/run[@number="1"]/data/table'
             f'[@schema="{SUBMISSIONS}" or @schema="{COMPLETIONS}" or @schema="time-info"]')
    xctrace("export", "--input", path, "--xpath", query, "--output", data)
    return metal_summary(ET.parse(toc), ET.parse(data), pid, base, replay_span)


def first_frame(window, log, meter):
    deadline = meter.now() + 20 * NS
    while meter.now() < deadline and window.poll() is None:
        if log.exists():
            with log.open() as source:
                line = source.readline()
            if line.endswith("\n"):
                return json.loads(line)["t"]
        time.sleep(.02)
    raise RuntimeError("No frame log; build Sheet with --features tooling,rune/frame-profile")


def run_window(binary, scenario, data, meter, trace=False):
    data.mkdir()
    env = dict(os.environ, SHEET_DATA_DIR=str(data), RUNE_DIRS_ROOT=str(data / "rune"),
               SHEET_MCP_ADDR="127.0.0.1:0")
    (data / "settings.json").write_text(json.dumps(dict(onboarded=True, automaticUpdates=False, theme="light")))
    design = seed(binary, env, scenario)
    log, console = data / "frames.jsonl", data / "sheet.log"
    start = 8 if trace else 3
    events = replay(scenario, start, 4 if trace else 1)
    cmd = [binary, "--scene", "editor"]
    if events:
        script = data / "events.json"
        script.write_text(json.dumps(events))
        cmd.extend(["--window-script", script])
    env.update(SHEET_SCENE_DESIGN=design, RUNE_OPEN_INACTIVE="1", RUNE_FRAME_LOG=str(log))
    with console.open("w") as output:
        window = subprocess.Popen(cmd, env=env, stdout=output, stderr=subprocess.STDOUT)
        try:
            base = first_frame(window, log, meter)
            active_start = base + int((start + .3) * NS)
            idle_start = base + (start + (26 if trace else 9)) * NS
            if trace:
                paths = {phase: data / f"{phase}.trace" for phase in ("active", "idle")}
                meter.wait_until(active_start)
                capture_metal(paths["active"], window.pid)
                meter.wait_until(idle_start)
                capture_metal(paths["idle"], window.pid)
            else:
                active = meter.interval(window.pid, active_start, 5)
                idle = meter.interval(window.pid, idle_start, 4)

            if window.poll() is not None:
                raise RuntimeError(f"Sheet exited during the benchmark (status {window.returncode})")
            rows = [json.loads(line) for line in log.read_text().splitlines(keepends=True)
                    if line.endswith("\n")]
            if any(r.get("missed", {}).get("occluded") for r in rows):
                raise RuntimeError("Sheet was occluded; keep the window visible and the display awake")
            if events and "rune-script-done" not in console.read_text(errors="replace"):
                raise RuntimeError("The window replay did not complete")
            with closing(sqlite3.connect((data / "sheet.db").as_uri() + "?mode=ro", uri=True)) as db:
                if db.execute("SELECT design_id FROM editor_focus").fetchone() != (design,):
                    raise RuntimeError("The benchmark design did not open in the editor")
            if not trace:
                metal_log = log.with_name(log.name + ".metal.jsonl")
                metal = ([json.loads(line) for line in metal_log.read_text().splitlines(keepends=True)
                          if line.endswith("\n")] if metal_log.exists() else None)
                result = dict(active=summarize(rows, active, metal), idle=summarize(rows, idle, metal))
                if scenario == "live-shaders-idle" and (not result["active"]["frames"]
                                                        or not result["idle"]["frames"]):
                    raise RuntimeError("Live shaders did not draw; check that Sheet is visible")
                if events and (not result["active"]["frames"]
                               or rows[-1]["t"] - base < (events[-1]["t"] - .2) * NS):
                    raise RuntimeError("The replay did not draw to the end; check that Sheet is visible")
                return result
        finally:
            if window.poll() is None:
                window.terminate()
                try:
                    window.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    window.kill()
                    window.wait()
    return {phase: export_metal(path, window.pid, base, (start, events[-1]["t"])
                                if events and phase == "active" else None)
            for phase, path in paths.items()}


def scenario_list(value):
    names = tuple(name.strip() for name in value.split(","))
    if any(name not in SCENARIOS for name in names) or len(set(names)) != len(names):
        raise argparse.ArgumentTypeError("choose unique comma-separated scenarios: " + ", ".join(SCENARIOS))
    return names


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--scenarios", type=scenario_list, default=SCENARIOS,
                        help="comma-separated subset (default: all seven)")
    parser.add_argument("--metal-trace", action="store_true",
                        help="capture active and idle submission stats in a separate run using Xcode's xctrace")
    parser.add_argument("--output", type=Path, help="also write the results as a JSON array")
    args = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("Run on macOS")
    if not args.binary.is_file() or not os.access(args.binary, os.X_OK):
        parser.error(f"Not an executable file: {args.binary}")
    binary = args.binary.resolve()
    results = []
    meter = ProcessMeter()
    with tempfile.TemporaryDirectory(prefix="sheet-canvas-") as folder:
        for scenario in args.scenarios:
            data = Path(folder) / scenario
            try:
                result = dict(scenario=scenario, active_workload="stationary" if scenario.endswith("-idle") else scenario,
                              **run_window(binary, scenario, data, meter))
                if args.metal_trace:
                    result["metal_trace"] = run_window(binary, scenario, data.with_name(scenario + "-trace"), meter, trace=True)
            except (OSError, ValueError, RuntimeError, sqlite3.Error, subprocess.SubprocessError, ET.ParseError) as error:
                sys.exit(f"{scenario}: {error}")
            results.append(result)
            print(json.dumps(result), flush=True)
    if args.output:
        args.output.write_text(json.dumps(results, indent=2) + "\n")


if __name__ == "__main__":
    main()

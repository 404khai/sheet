#!/usr/bin/env python3
"""Measure real Sheet processes on an isolated X11 display, via bench-scale.py."""

import csv
import ctypes
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time


def cpu_clock(pid):
    clock = ctypes.c_int()
    error = ctypes.CDLL(None).clock_getcpuclockid(pid, ctypes.byref(clock))
    if error:
        raise OSError(error, os.strerror(error))
    return clock.value


def sample(proc, clock):
    if proc.poll() is not None:
        raise RuntimeError(f"Sheet exited with {proc.returncode}")
    return time.monotonic_ns(), time.clock_gettime_ns(clock)


def usage(start, end):
    return 100 * (end[1] - start[1]) / (end[0] - start[0])


def rss(pid):
    lines = Path(f"/proc/{pid}/status").read_text().splitlines()
    info = {line.split(":")[0]: int(line.split()[1]) / 1024 for line in lines
            if line.startswith(("VmHWM:", "VmRSS:", "RssAnon:", "RssFile:"))}
    return info["VmRSS"], info["VmHWM"], info["RssAnon"], info["RssFile"]


def wait_for(proc, condition, label):
    end = time.monotonic() + 30
    while time.monotonic() < end and proc.poll() is None:
        value = condition()
        if value:
            return value
        time.sleep(0.05)
    raise RuntimeError(f"Did not observe {label} in a live window")


def focus(data):
    with closing(sqlite3.connect(f"file:{data}/sheet.db?mode=ro", uri=True)) as db:
        return db.execute("SELECT design_id FROM editor_focus").fetchone()


def mirror(binary, data, env):
    root = data / "checkout"
    root.mkdir()
    # Attach the generated catalog in bulk, then have Sheet itself export
    # every document. All writes stay in the per-process temporary directory.
    def project(*args):
        return json.loads(subprocess.check_output([binary, "project", *args], env=env, timeout=120))

    path = project("open", root)["root"]
    with closing(sqlite3.connect(data / "sheet.db")) as db, db:
        db.execute("""INSERT INTO project_design(design_id, user_id, root)
                      SELECT id, user_id, ? FROM design""", (path,))
    if not project("sync")["synced"] or sum(1 for _ in root.glob("designs/*/frames/*.json")) != 100_000:
        raise RuntimeError("The complete generated project did not reach disk")
    return root


def check_sync(proc, data, root):
    # Replacing a frame after the idle interval must wake the worker.
    folder = root / "designs/storyboard-0000"
    key = json.loads((folder / "document.json").read_text())["id"]
    file = next((folder / "frames").glob("*.json"))
    node, = json.loads(file.read_text()).keys()
    tmp = file.with_suffix(".tmp")
    tmp.write_text(file.read_text().replace("400px", "403px"))
    start = time.monotonic()
    tmp.replace(file)

    def updated():
        with closing(sqlite3.connect(f"file:{data}/sheet.db?mode=ro", uri=True)) as db:
            revision, document = db.execute("SELECT revision, canvas_document FROM design WHERE id = ?", (key,)).fetchone()
            return revision > 1 and json.loads(document)["nodes"][node]["styles"]["width"] == "403px"

    wait_for(proc, updated, "the external frame edit")
    return time.monotonic() - start


def window(binary, library, scene, data, log):
    """Run inside a fresh Xvfb. No developer input is sent to another display."""
    if scene != "empty":
        shutil.copyfile(library / "sheet.db", data / "sheet.db")
    (data / "settings.json").write_text(json.dumps(dict(onboarded=True, gitTourSeen=True,
        automaticUpdates=False, backgroundAgents=False, webCaptureOpened=True)))
    env = dict(os.environ, HOME=str(data), XDG_RUNTIME_DIR=str(data), SHEET_DATA_DIR=str(data),
               SHEET_SQLITE_PATH=str(data / "sheet.db"), SHEET_MCP_ADDR="127.0.0.1:0")
    if scene == "project":
        root = mirror(binary, data, env)
    start = time.monotonic_ns()
    proc = subprocess.Popen([binary], env=env, stdout=log, stderr=subprocess.STDOUT)
    done = threading.Event()
    intervals = []
    monitor = None
    try:
        clock = cpu_clock(proc.pid)

        def record():
            previous = (start, 0)
            while not done.wait(1):
                if proc.poll() is not None:
                    return
                current = sample(proc, clock)
                intervals.append(usage(previous, current))
                previous = current

        # Independently observe startup, idle and motion at one-second
        # intervals. The meter's CPU belongs to the Python parent.
        monitor = threading.Thread(target=record)
        monitor.start()
        time.sleep(2)
        if scene != "empty":
            wait_for(proc, lambda: sum(p.stat().st_size > 0 for p in (data / "thumbnails").glob("*.png")) >= 12,
                     "twelve cold thumbnails")
        if scene == "editor":
            subprocess.run(["xdotool", "mousemove", "120", "124", "click", "1", "mousemove", "574", "312"], check=True)
            selected = wait_for(proc, lambda: focus(data), "an open design")
            if not selected[0].startswith("design_"):
                raise RuntimeError(f"Unexpected focus {selected}")
        time.sleep(5)
        covers = {}
        if scene in ("library", "copies", "project"):
            hashes = sorted(hashlib.sha256(p.read_bytes()).digest()
                            for p in (data / "thumbnails").glob("*.png") if p.stat().st_size)
            if len(hashes) < 12 or len(set(hashes)) != (1 if scene == "copies" else len(hashes)):
                raise RuntimeError(f"Unexpected cover variety for {scene}: {len(set(hashes))} of {len(hashes)}")
            covers = dict(covers=len(hashes), unique_covers=len(set(hashes)),
                          covers_sha256=hashlib.sha256(b"".join(hashes)).hexdigest())
        idle_start = sample(proc, clock)
        ready, high, anon, files = rss(proc.pid)
        time.sleep(75 if scene == "project" else 30)
        idle_end = sample(proc, clock)
        result = dict(ready_rss_mib=ready, ready_anon_mib=anon, ready_file_mib=files, peak_rss_mib=high,
                      setup_cpu_s=idle_start[1] / 1e9, setup_wall_s=(idle_start[0] - start) / 1e9,
                      idle_s=(idle_end[0] - idle_start[0]) / 1e9, idle_cpu_pct=usage(idle_start, idle_end), **covers)
        if scene == "editor":
            # 6 s of real wheel input. Deliver the events in a separate process,
            # outside the CPU meter, in alternating directions.
            clicks = ["xdotool"]
            for button, count in [("5", 30), ("4", 30)] * 5 + [("5", 35), ("4", 25)]:
                clicks += ["click", "--repeat", str(count), "--delay", "17", button]
            active = [sample(proc, clock)]
            with subprocess.Popen(clicks) as driver:
                for _ in range(6):
                    time.sleep(1)
                    active.append(sample(proc, clock))
                if driver.wait(timeout=10):
                    raise RuntimeError("Wheel replay failed")
            if focus(data) != selected:
                raise RuntimeError("The design changed during wheel replay")
            result.update(active_s=(active[-1][0] - active[0][0]) / 1e9,
                          active_cpu_pct=usage(active[0], active[-1]),
                          peak_1s_cpu_pct=max(map(usage, active, active[1:])))
            result["peak_rss_mib"] = max(high, rss(proc.pid)[1])
            # Return Home to persist the camera and prove that the window
            # processed the unbalanced replay. This is outside the timers.
            subprocess.run(["xdotool", "mousemove", "218", "24", "click", "1"], check=True)

            def moved():
                with closing(sqlite3.connect(f"file:{data}/sheet.db?mode=ro", uri=True)) as db:
                    return db.execute("SELECT 1 FROM design_view_state WHERE design_id = ? AND pan_y <> 25", selected).fetchone()

            wait_for(proc, moved, "the camera change")
        if scene == "project":
            result["external_edit_s"] = check_sync(proc, data, root)
            result["peak_rss_mib"] = max(high, rss(proc.pid)[1])
        done.set()
        monitor.join()
        # Replay-aligned seconds and launch-aligned seconds can straddle
        # different work. Report the highest full interval on either clock.
        result["window_peak_1s_cpu_pct"] = max(max(intervals), result.get("peak_1s_cpu_pct", 0))
        result["peak_rss_mib"] = max(result["peak_rss_mib"], rss(proc.pid)[1])
        return result
    finally:
        done.set()
        if monitor is not None and monitor.is_alive():
            monitor.join()
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


def main(builds, library, output, rounds):
    results = []
    covers = {}
    fields = ["round", "scene", "version", "ready_rss_mib", "ready_anon_mib", "ready_file_mib", "peak_rss_mib",
              "setup_cpu_s", "setup_wall_s", "idle_s", "idle_cpu_pct", "active_s", "active_cpu_pct", "peak_1s_cpu_pct",
              "external_edit_s", "window_peak_1s_cpu_pct", "covers", "unique_covers", "covers_sha256"]
    for n in range(1, rounds + 1):
        for i, scene in enumerate(("empty", "library", "editor", "project", "copies")):
            seed = library.parent / "copies" if scene == "copies" else library
            for version in (("base", "head") if (n + i) % 2 else ("head", "base")):
                args = ["xvfb-run", "-a", "-s", "-screen 0 1440x900x24", sys.executable,
                        str(Path(__file__).resolve()), "--window", str(builds / version / "sheet"),
                        str(seed), scene, str(output / f"{n}-{version}-{scene}-window.log")]
                record = json.loads(subprocess.check_output(args))
                if "covers_sha256" in record and covers.setdefault((n, scene), record["covers_sha256"]) != record["covers_sha256"]:
                    raise ValueError(f"{scene} thumbnail pixels differ between builds in round {n}")
                print(n, version, scene, record, flush=True)
                results.append(dict(round=n, scene=scene, version=version, **record))
                with (output / "windows.csv").open("w", newline="") as out:
                    writer = csv.DictWriter(out, fieldnames=fields, lineterminator="\n")
                    writer.writeheader()
                    writer.writerows(results)


if __name__ == "__main__":
    if sys.argv[1] == "--window":
        _, _, exe, seed, scene, log_path = sys.argv
        with tempfile.TemporaryDirectory() as work, open(log_path, "w") as log:
            print(json.dumps(window(Path(exe), Path(seed), scene, Path(work), log)))
    else:
        main(*map(Path, sys.argv[1:4]), int(sys.argv[4]))

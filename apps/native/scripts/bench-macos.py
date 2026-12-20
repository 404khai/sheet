"""Exercise a real Sheet window against a disposable catalog. See docs/performance.md."""

import argparse
import ctypes
import json
import math
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import time


def tool(binary, env, method, **arguments):
    requests = [
        ("initialize", {"clientInfo": {"name": "Bench", "version": "1.0"},
                        "protocolVersion": "2025-03-26", "capabilities": {}}),
        ("tools/call", {"name": method, "arguments": arguments}),
    ]
    data = "".join(json.dumps(dict(jsonrpc="2.0", id=i, method=m, params=p)) + "\n"
                   for i, (m, p) in enumerate(requests, 1))
    run = subprocess.run([binary, "mcp", "--stdio"], input=data, text=True,
                         stdout=subprocess.PIPE, env=env, check=True, timeout=60)
    result = json.loads(run.stdout.splitlines()[-1])["result"]
    if result.get("isError"):
        raise RuntimeError(result["content"][0]["text"])
    return json.loads(result["content"][0]["text"])


def seed(binary, env):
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
    design = tool(binary, env, "createDesign", name="Frame Bench")["id"]
    result = tool(binary, env, "writeHtml", designId=design, html=html)
    if len(result["rootIds"]) != 12:
        raise RuntimeError("Expected 12 independent frames")
    return design


def replay():
    for i in range(720):
        event = dict(t=1+i/120, x=685, y=347)
        if i < 360:
            yield dict(event, type="wheel", dx=3*math.cos(i/25), dy=2*math.sin(i/13))
        else:
            yield dict(event, type="magnify", delta=.009 if i < 540 else 1/1.009-1)


def usage(pid):
    info = (ctypes.c_uint64 * 12)()
    lib = ctypes.CDLL("/usr/lib/libproc.dylib", use_errno=True)
    if lib.proc_pid_rusage(pid, 0, ctypes.byref(info)) != 0:
        raise OSError(ctypes.get_errno(), "Could not read Sheet's rusage_info_v0")
    timebase = (ctypes.c_uint32 * 2)()
    ctypes.CDLL("/usr/lib/libSystem.B.dylib").mach_timebase_info(ctypes.byref(timebase))
    return (info[2] + info[3]) * timebase[0] / timebase[1], info[5]


def measure(binary, env, data, scene, seconds):
    log = data / f"{scene}.jsonl"
    script = data / f"{scene}.json"
    events = list(replay()) if scene == "editor" else [dict(t=.62, type="wheel", x=700, y=360, dx=1, dy=1)]
    script.write_text(json.dumps(events))
    cmd = [binary, "--scene", scene, "--window-script", script]
    console = data / f"{scene}.log"
    with console.open("w") as output:
        window = subprocess.Popen(cmd, env=dict(env, RUNE_OPEN_INACTIVE="1", RUNE_FRAME_LOG=str(log)),
                                  stdout=output, stderr=subprocess.STDOUT)
        try:
            time.sleep(events[-1]["t"] + 7)
            if window.poll() is not None or not log.exists() or not log.stat().st_size:
                raise RuntimeError("No frame log; build Sheet with --features rune/frame-profile")
            rows = [json.loads(line) for line in log.read_text().splitlines()]
            if any(row.get("missed", {}).get("occluded") for row in rows):
                raise RuntimeError("Sheet was occluded. Keep the test window visible and retry.")
            if ("rune-script-done" not in console.read_text(errors="replace")
                    or rows[-1]["t"] - rows[0]["t"] < (events[-1]["t"] - .1) * 1e9):
                raise RuntimeError("The replay did not draw to the end. Check that the screen is awake and Sheet is visible.")
            with sqlite3.connect(f"file:{data}/sheet.db?mode=ro", uri=True) as db:
                def focus():
                    return db.execute("SELECT design_id, updated_at FROM editor_focus").fetchone()
                first = focus()
                if scene == "editor" and (not first or first[0] != env["SHEET_SCENE_DESIGN"]):
                    raise RuntimeError("The fixture did not open in the editor")
                cpu, wakes = usage(window.pid)
                start = time.monotonic_ns()
                time.sleep(seconds)
                end_cpu, end_wakes = usage(window.pid)
                elapsed = time.monotonic_ns() - start
                refreshed = focus() != first
            db.close()
            extra = [json.loads(line) for line in log.read_text().splitlines()[len(rows):]]
            percent = (end_cpu - cpu) * 100 / elapsed
            report = dict(scene=scene, seconds=elapsed / 1e9, idle_cpu_pct=percent,
                          interrupt_wakes=end_wakes-wakes, idle_frames=len(extra), focus_changed=refreshed)
            if extra:
                report.update(idle_inputs=sum(r["inputs"] for r in extra), first_redraw=extra[0]["why"],
                              sources=sorted({Path(s).name for r in extra for s in r["asked"] + r["wakers"]}))
            if scene == "editor":
                active = [r for r in rows if 1e9 <= r["t"] - rows[0]["t"] < 7e9]
                if len(active) < 2:
                    raise RuntimeError("No usable camera replay")
                gaps = sorted((b["t"]-a["t"])/1e6 for a, b in zip(active, active[1:]))
                report.update(replay_frames=len(active), gap_ms_median=gaps[len(gaps)//2],
                              gap_ms_p95=gaps[math.ceil(len(gaps)*.95)-1])
            print(json.dumps(report), flush=True)
            return not extra and not refreshed and percent < .5
        finally:
            if window.poll() is None:
                window.terminate()
                try:
                    window.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    window.kill()
                    window.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--seconds", type=int, default=45)
    parser.add_argument("--scene", choices=["editor", "home-light"])
    args = parser.parse_args()
    if sys.platform != "darwin" or args.seconds < 1:
        parser.error("Run on macOS with a positive measurement duration")
    binary = args.binary.resolve(strict=True)
    with tempfile.TemporaryDirectory() as folder:
        data = Path(folder)
        (data / "settings.json").write_text(json.dumps(dict(onboarded=True, automaticUpdates=False, theme="light")))
        env = dict(os.environ, SHEET_DATA_DIR=folder, RUNE_DIRS_ROOT=str(data / "rune"), SHEET_MCP_ADDR="127.0.0.1:0")
        env["SHEET_SCENE_DESIGN"] = seed(binary, env)
        scenes = [args.scene] if args.scene else ["editor", "home-light"]
        results = [measure(binary, env, data, scene, args.seconds) for scene in scenes]
        if not all(results):
            sys.exit("Idle check failed. Exclude external input or focus changes before comparing runs.")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Replay identical input in two Sheet tooling builds and compare every PNG."""

import argparse
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import runpy
import sqlite3
import subprocess
import tempfile


def replay():
    events = [dict(t=.10, type="move", x=580, y=290)]
    for i in range(24):
        events.append(dict(t=.25 + i / 60, type="wheel", x=720, y=410, dx=3., dy=-6.))
        events.append(dict(t=.8 + i / 60, type="magnify", x=700, y=430, delta=.027))
    return sorted(events, key=lambda event: event["t"])


def render(binary, catalog, design, output, script):
    output.mkdir()
    shots = []
    for name in ("editor", "layers", "inspector", "motion", "layers-dark", "accessible", "replay"):
        with tempfile.TemporaryDirectory() as work:
            target = Path(work) / "sheet.db"
            with closing(sqlite3.connect(catalog)) as a, closing(sqlite3.connect(target)) as b:
                a.backup(b)  # Include the WAL.
                if not b.execute("SELECT id FROM design WHERE id=? AND revision>0", (design,)).fetchone():
                    raise RuntimeError("The test design is missing from the copy")
            env = dict(os.environ, SHEET_DATA_DIR=work, SHEET_SQLITE_PATH=str(target), SHEET_SCENE_DESIGN=design)
            snap = output / f"{name}.png"
            scene = {"accessible": "inspector", "replay": "editor"}.get(name, name)
            args = [binary, "--snap", snap, "--scene", scene, "--size", "1440x900", "--scale", "1", "--fps", "60"]
            if name == "replay":
                args.extend(["--frames", "96", "--script", script, "--out", output / "frames",
                             "--trace", output / "poses.jsonl"])
            else:
                # Selection feedback ages on wall time. Let it finish for
                # stills, and keep the gesture replay on the virtual clock.
                args.extend(["--settle", "--realtime", "--frames", "48"])
                if name == "accessible":
                    args.extend(["--prefer", "reduce-motion,reduce-transparency"])
                shots.append(snap)
            with (output / f"{name}.log").open("w") as log:
                subprocess.run(args, env=env, stdout=log, stderr=subprocess.STDOUT, check=True, timeout=120)
    frames = sorted((output / "frames").glob("*.png"))
    if (len(frames) != 96 or len({hashlib.sha256(p.read_bytes()).digest() for p in frames}) < 36
            or "/canvas/camera" not in (output / "poses.jsonl").read_text()):
        raise RuntimeError("Expected 96 frames of visible camera movement")
    return [p.relative_to(output) for p in shots + frames]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("builds", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    builds, output = args.builds.resolve(), args.output.resolve()
    output.mkdir(parents=True)
    seed = runpy.run_path(str(Path(__file__).with_name("bench-canvas-gpu.py")))["seed"]
    script = output / "events.json"
    script.write_text(json.dumps(replay()))
    with tempfile.TemporaryDirectory() as work:
        catalog = Path(work) / "sheet.db"
        env = dict(os.environ, SHEET_DATA_DIR=work, SHEET_SQLITE_PATH=str(catalog))
        design = seed(builds / "base/sheet-tooling", env, "stock-pan-zoom")
        a, b = [render(builds / tag / "sheet-tooling", catalog, design, output / tag, script)
                for tag in ("base", "head")]
    if a != b:
        raise RuntimeError("Different output sets")
    digest = hashlib.sha256()
    for path in a:
        before = (output / "base" / path).read_bytes()
        if before != (output / "head" / path).read_bytes():
            raise RuntimeError(f"PNG mismatch in {path}, compare the captures in {output}")
        if path.parent.name == "frames":
            digest.update(before)
    print("Six stills and 96 replay frames match byte for byte")
    print("Replay PNGs, SHA-256", digest.hexdigest())


if __name__ == "__main__":
    main()

"""Small failure fixtures for the native benchmark drivers. Run with unittest."""

import contextlib
import importlib.util
import io
import os
import re
import sqlite3
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch


def load_script(name):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


driver = load_script("mcp-load")
bench = load_script("bench-native")
canvas = load_script("bench-canvas-gpu")


class CanvasSummaryTests(unittest.TestCase):
    def test_drawable_sizes_whole_reasons_and_metal_time_use_active_interval(self):
        frame = dict.fromkeys(canvas.STAGES, None)
        rows = [
            dict(frame, t=10, damage=None, whole="apple tbdr size", why=[],
                 drawable={"size": [2880, 1800]}),
            dict(frame, t=11, damage=[[0, 0, 1, 1]], why=[],
                 drawable={"size": [2880, 1800]}),
            dict(frame, t=20, damage=None, whole="outside", why=[],
                 drawable={"size": [1440, 900]}),
        ]
        metal = [{"t": 10, "gpu_exec_ns": 4_000_000},
                 {"t": 11, "gpu_exec_ns": None},
                 {"t": 20, "gpu_exec_ns": 40_000_000}]
        result = canvas.summarize(rows, (10, 20, {}), metal)
        self.assertEqual(result["drawable_sizes"], [(2880, 1800)])
        self.assertEqual(result["damage_reasons"], {"apple tbdr size": 1})
        self.assertEqual(result["partial_redraws"], 1)
        self.assertEqual(result["metal_submissions"], 2)
        self.assertIsNone(result["gpu_exec_ms_per_frame"])
        metal[1]["gpu_exec_ns"] = 2_000_000
        self.assertEqual(canvas.summarize(rows, (10, 20, {}), metal)["gpu_exec_ms_per_frame"], 3)


class AggregateTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.rows = ["cycle,lane,tool,send_lag_us,scheduled_to_reply_us\n"]
        self.rows.extend(f"{cycle},{lane},{tool},10,30\n"
                         for cycle in range(8, 208) for lane, tool in enumerate(bench.TOOLS))
        for tag in ("base", "head"):
            folder = self.root / "1" / tag
            folder.mkdir(parents=True)
            (folder / "server.log").write_text("CPU 1.0 s, peak RSS 10.0 MiB\n")
            (folder / "server.csv").write_text("".join(self.rows))

    def summarize(self):
        args = ["bench-native.py", "base", "head", str(self.root), "--rounds", "1", "--only", "server", "--summarize"]
        with patch.object(sys, "argv", args):
            bench.main()

    def test_truncated_build_does_not_replace_any_prior_aggregate(self):
        self.summarize()
        for target in self.root.glob("*.csv"):
            target.write_text("previous\n")
        path = self.root / "1" / "head" / "server.csv"
        path.write_text("".join(self.rows[:-1]))
        with self.assertRaisesRegex(ValueError, re.escape(str(path)) + ".*1599.*1600"):
            self.summarize()
        for name in ("rounds", "tails", "summary"):
            self.assertEqual((self.root / f"{name}.csv").read_text(), "previous\n")

    def test_equal_truncation_of_both_builds_is_also_invalid(self):
        for path in self.root.glob("1/*/server.csv"):
            path.write_text("".join(self.rows[:-1]))
        with self.assertRaisesRegex(ValueError, r"base.*server\.csv.*1599.*1600"):
            self.summarize()
        self.assertFalse(list(self.root.glob("*.csv")))

    def test_replacing_a_missing_sample_with_a_duplicate_is_invalid(self):
        self.rows[-1] = self.rows[-2]
        (self.root / "1" / "head" / "server.csv").write_text("".join(self.rows))
        with self.assertRaisesRegex(AssertionError, r"head.*server\.csv"):
            self.summarize()
        self.assertFalse(list(self.root.glob("*.csv")))


class CatalogTests(unittest.TestCase):
    def test_warm_home_rejects_missing_empty_and_corrupt_tiles(self):
        with tempfile.TemporaryDirectory() as data:
            root = Path(data)
            with contextlib.closing(sqlite3.connect(root / "sheet.db")) as db:
                db.executescript("""
                    CREATE TABLE design(id TEXT, revision INTEGER);
                    INSERT INTO design VALUES ('demo', 3);
                    CREATE TABLE asset_clock(id INTEGER, stamp INTEGER);
                    INSERT INTO asset_clock VALUES (1, 5);
                """)
            folder = root / "thumbnails"
            folder.mkdir()
            (folder / "demo@2-5.png").touch()
            tile = folder / "demo@3-5.png"
            for payload in (None, b"", b"\x89PNG\r\n\x1a\ntruncated"):
                if payload is not None:
                    tile.write_bytes(payload)
                with self.subTest(payload=payload), self.assertRaisesRegex(RuntimeError, tile.name):
                    driver.warm_thumbnail(root, "demo")


class ChildSignalTests(unittest.TestCase):
    def test_silent_child_has_a_deadline_for_each_handshake(self):
        read, write = os.pipe()
        with os.fdopen(read) as source:
            signals = driver.ChildSignals(source)
            try:
                for signal in ("MCP URL", "editor ready"):
                    with self.assertRaisesRegex(TimeoutError, signal):
                        signals.expect(signal, timeout=0.02)
            finally:
                os.close(write)
                signals.reader.join(timeout=2)
            self.assertFalse(signals.reader.is_alive())

    def test_diagnostics_drain_through_both_handshakes_and_exit(self):
        noise = "slow call\n" * 100_000
        stream = io.StringIO(f"starting\nhttp://127.0.0.1:8123/mcp\neditor ready\n{noise}")
        with contextlib.redirect_stderr(io.StringIO()) as log:
            signals = driver.ChildSignals(stream)
            self.assertEqual(signals.expect("MCP URL", timeout=2), 8123)
            signals.expect("editor ready", timeout=2)
            signals.reader.join(timeout=2)
            self.assertFalse(signals.reader.is_alive())
            self.assertEqual(log.getvalue(), "starting\n" + noise)
            with self.assertRaisesRegex(RuntimeError, "end of stderr"):
                signals.expect("editor ready", timeout=2)


if __name__ == "__main__":
    unittest.main()

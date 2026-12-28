"""Small failure fixtures for the native benchmark drivers. Run with unittest."""

import contextlib
import importlib.util
import io
import json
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
macos = load_script("bench-macos")
tokens = load_script("mcp-tokens")
scale = load_script("bench-scale")
workers = load_script("bench-workers")


class ScaleTests(unittest.TestCase):
    def test_scale_requires_every_action_and_sample_and_retains_the_slowest(self):
        with tempfile.TemporaryDirectory() as work:
            log = Path(work) / "catalog.log"
            samples = ["test benchmarks::scale::catalog ... scale,refresh,1000,2000",
                       "scale,palette,1000,3000", "scale,refresh,7000,10000", "scale,palette,2000,11000"]
            log.write_text("\n".join(samples))
            metrics = {row["action"]: row for row in scale.rows(log, "catalog", 2)}
            self.assertEqual(metrics["refresh"]["median_us"], 4)
            self.assertEqual(metrics["refresh_through_frame"]["p95_us"], 10)
            self.assertEqual(metrics["palette_through_frame"]["max_us"], 11)
            for missing in (samples[:-1], samples[::2]):
                log.write_text("\n".join(missing))
                with self.assertRaises(ValueError):
                    list(scale.rows(log, "catalog", 2))

    def test_worker_measurements_isolate_settings_and_require_both_metrics(self):
        with tempfile.TemporaryDirectory() as work:
            log = Path(work) / "cores.log"

            def sample(command, *, env, stdout, **options):
                self.assertEqual(env["SHEET_BENCH_FRAME_THREADS"], "4")
                self.assertNotIn("SHEET_BENCH_BACKGROUND", env)
                self.assertNotIn("SHEET_BENCH_EQUAL_BATCHES", env)
                stdout.write("frame workers: 4, skewed: true\nprepare,10,20,6960\n")
                if complete:
                    stdout.write("through_view,50,80,6960\n")
                stdout.write("1 passed; 0 failed\n")

            with patch.dict(os.environ, SHEET_BENCH_BACKGROUND="1", SHEET_BENCH_EQUAL_BATCHES="1"), \
                    patch.object(workers.subprocess, "run", side_effect=sample):
                complete = True
                rows = list(workers.measure("test", 32, True, "4", False, log))
                self.assertEqual([row["metric"] for row in rows], ["prepare", "through_view"])
                complete = False
                with self.assertRaises(ValueError):
                    list(workers.measure("test", 32, True, "4", False, log))


class TokenSurfaceTests(unittest.TestCase):
    def test_comparisons_use_advertised_groups_and_keep_standalones(self):
        compact = {"design", "catalog", "inspect", "writeHtml", "exportDesign"}
        cases = (
            ("createDesign", {"name": "Tokens"}, "design"),
            ("listShaders", {}, "catalog"),
            ("listFramePresets", {}, "catalog"),
            ("getWebDocument", {"designId": "demo", "fields": ["stylesheets"]}, "inspect"),
            ("getWebHTML", {"designId": "demo", "rootId": "frame"}, "inspect"),
            ("getWebCSS", {"designId": "demo"}, "inspect"),
            ("writeHtml", {"designId": "demo", "html": "<main/>"}, None),
            ("exportDesign", {"designId": "demo", "format": "tsx"}, None),
        )
        legacy = {op for op, _, _ in cases}
        for op, fields, group in cases:
            with self.subTest(op=op):
                direct = dict(name=op, arguments=fields)
                self.assertEqual(tokens.tool_params(op, fields, legacy), direct)
                self.assertEqual(tokens.tool_params(op, fields, compact),
                                 dict(name=group, arguments=dict(op=op, **fields)) if group else direct)


class BenchmarkWireTests(unittest.TestCase):
    def test_load_comparison_preserves_flat_current_calls_and_old_baseline_calls(self):
        def catalog(*names):
            return {"tools": [{"name": name} for name in names]}

        self.assertFalse(driver.comparison_uses_legacy_tools(catalog("design")))
        self.assertTrue(driver.comparison_uses_legacy_tools(catalog("createDesign")))
        self.assertFalse(driver.comparison_uses_legacy_tools(catalog("design", "createDesign")))
        with self.assertRaises(RuntimeError):
            driver.comparison_uses_legacy_tools(catalog("writeHtml"))
        fields = dict(op="getWebDocument", designId="demo", rootId="frame")
        self.assertEqual(driver.tool_params("inspect", fields), dict(name="inspect", arguments=fields))
        self.assertEqual(driver.tool_params("inspect", fields, legacy=True),
                         dict(name="getWebDocument", arguments=dict(designId="demo", rootId="frame")))
        self.assertEqual(fields["op"], "getWebDocument")
        args = dict(designId="demo", text="Updated.", nodeId="text")
        self.assertEqual(driver.tool_params("setText", args, legacy=True), dict(name="setText", arguments=args))

    def test_window_seeds_use_design_and_insert_groups(self):
        for module, name, scenario in ((macos, "Frame Bench", ()),
                                        (canvas, "static-shaders-idle", ("static-shaders-idle",))):
            with self.subTest(script=module.__name__):
                calls = []

                def run(command, *, input, **options):
                    request = json.loads(input.splitlines()[1])
                    self.assertEqual(command, ["sheet", "mcp", "--stdio"])
                    self.assertEqual(request["method"], "tools/call")
                    params = request["params"]
                    calls.append(params)
                    data = {"design": {"id": "demo"}, "writeHtml": {"rootIds": ["frame"] * (12 if not scenario else 6)},
                            "insert": {}}[params["name"]]
                    return module.subprocess.CompletedProcess(command, 0, stdout=json.dumps({
                        "id": 2, "result": {"content": [{"text": json.dumps(data)}]},
                    }))

                with patch.object(module.subprocess, "run", side_effect=run):
                    self.assertEqual(module.seed("sheet", {}, *scenario), "demo")
                self.assertEqual(calls[0], dict(name="design", arguments=dict(op="createDesign", name=name)))
                self.assertEqual(calls[1]["name"], "writeHtml")
                self.assertEqual(set(calls[1]["arguments"]), {"designId", "html"})
                self.assertEqual(len(calls), 6 if scenario else 2)
                for i, call in enumerate(calls[2:]):
                    self.assertEqual(call, dict(name="insert", arguments=dict(
                        op="insertShader", designId="demo", shader="mesh-gradient", width=300, height=200,
                        left=i % 3 * 380 + 30, top=i // 3 * 250 + 25, params={"speed": 0},
                    )))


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

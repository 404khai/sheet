#!/usr/bin/env python3
"""Measure how much text sheet-mcp puts in an agent's context.

Pass one binary, or a baseline and a changed one to compare them. Every binary builds the same
three-frame design over stdio in a temporary catalog. Counts are characters of the MCP result.
"""

import argparse
import json
import os
import subprocess
import tempfile

TOKENS = ":root{" + "".join(
    f"--color-{name}-{step}:#{(at * 977 + step * 31) % 0xffffff:06x};"
    for at, name in enumerate(("ink", "paper", "accent", "line", "muted", "good")) for step in (100, 300, 500, 700)
) + "}"
CSS = TOKENS + (
    ".screen{display:flex;flex-direction:column;gap:12px;padding:24px;background:var(--color-paper-100);color:var(--color-ink-700)}"
    ".card{display:flex;justify-content:space-between;padding:16px;border-radius:12px;border:1px solid var(--color-line-300)}"
    ".title{font-size:16px;font-weight:600}.value{font-size:14px;color:var(--color-muted-500)}"
)


def screen(at):
    cards = "".join(
        f"<div class='card' data-name='Card {i}'><span class='title'>Account {at}-{i}</span>"
        f"<span class='value' style='letter-spacing:0.2px'>Balance {i * 37}.00</span></div>" for i in range(24)
    )
    return (f"<style>{CSS}.accent-{at}{{color:var(--color-accent-500)}}</style>"
            f"<main class='screen' data-name='Screen {at}' style='width:402px;height:1800px'>"
            f"<h1 class='accent-{at}'>Screen {at}</h1>{cards}</main>")


def measure(binary):
    with tempfile.TemporaryDirectory() as data:
        server = subprocess.Popen(
            [binary, "--stdio"], env=dict(os.environ, SHEET_DATA_DIR=data), text=True,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        )

        def rpc(method, params):
            print(json.dumps(dict(jsonrpc="2.0", id=1, method=method, params=params)), file=server.stdin, flush=True)
            reply = json.loads(server.stdout.readline())
            if "error" in reply:
                raise RuntimeError(f"{method}: {reply['error']}")
            return reply["result"]

        def tool(name, /, **args):
            result = rpc("tools/call", dict(name=name, arguments=args))
            text = result["content"][0]["text"]
            if result.get("isError"):
                raise RuntimeError(f"{name}: {text}")
            return text

        def size(name, /, **args):
            return len(tool(name, **args))

        def budget(name, /, **args):
            """Older servers refuse `maxBytes` on a whole read, so an agent pays for all of it."""
            try:
                return size(name, **args, maxBytes=8192)
            except RuntimeError:
                return size(name, **args)

        try:
            start = rpc("initialize", dict(protocolVersion="2025-06-18", capabilities={}, clientInfo=dict(name="tokens")))
            rows = {
                "initialize instructions": len(start["instructions"]),
                "tools/list": len(json.dumps(rpc("tools/list", {}), separators=(",", ":"), ensure_ascii=False)),
                "listShaders": size("listShaders"),
                "listFramePresets": size("listFramePresets"),
            }
            design = json.loads(tool("createDesign", name="Tokens"))["id"]
            roots = [json.loads(tool("writeHtml", designId=design, html=screen(at)))["rootIds"][0] for at in range(3)]
            at = dict(designId=design)
            one = dict(at, rootId=roots[0])
            rows |= {
                "getWebDocument": size("getWebDocument", **at),
                "getWebDocument fields:[stylesheets]": size("getWebDocument", **at, fields=["stylesheets"]),
                "getWebDocument maxBytes:8192": budget("getWebDocument", **at),
                "getWebDocument rootId": size("getWebDocument", **one),
                "getWebDocument rootId, fields:[nodes]": size("getWebDocument", **one, fields=["nodes"]),
                "getWebHTML": size("getWebHTML", **at),
                "getWebHTML rootId": size("getWebHTML", **one),
                "getWebCSS": size("getWebCSS", **at),
                "getWebCSS rootId": size("getWebCSS", **one),
                "exportDesign html": size("exportDesign", **at, format="html"),
                "exportDesign tsx": size("exportDesign", **at, format="tsx"),
            }
            return rows
        finally:
            server.terminate()
            server.wait(timeout=10)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", nargs="+", help="one sheet-mcp, or a baseline and a changed one")
    args = parser.parse_args()
    if len(args.binary) > 2:
        parser.error("Pass one or two binaries")
    runs = [measure(os.path.abspath(binary)) for binary in args.binary]
    heads = ["Characters"] if len(runs) == 1 else ["Before", "After", "Change"]
    print("| Response | " + " | ".join(heads) + " |")
    print("| --- |" + " ---: |" * len(heads))
    for name in runs[0]:
        cells = [f"{run[name]:,}" for run in runs]
        if len(runs) == 2:
            cells.append(f"{(runs[1][name] / runs[0][name] - 1) * 100:+.1f}%")
        print(f"| {name} | " + " | ".join(cells) + " |")


if __name__ == "__main__":
    main()

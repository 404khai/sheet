#!/usr/bin/env python3
"""Compare two local sheet-mcp builds with the same library, icon names and phone screen.

No model calls. The optional --tokens mode needs tiktoken. Time includes the stdio
round trip and JSON-RPC decode. Counts cover only tool arguments and returned text.
"""

import argparse
import json
import os
import re
import shutil
import statistics
import subprocess
import tempfile
import time
from contextlib import contextmanager
from pathlib import Path


def wire(value):
    return json.dumps(value, separators=(",", ":"), ensure_ascii=False)


@contextmanager
def serve(binary, data):
    with subprocess.Popen(
        [binary, "--stdio"],
        env=dict(os.environ, SHEET_DATA_DIR=str(data)),
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        text=True,
    ) as server:

        def rpc(method, params):
            print(
                wire({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}),
                file=server.stdin,
                flush=True,
            )
            reply = json.loads(server.stdout.readline())
            if "error" in reply:
                raise RuntimeError(reply["error"])
            return reply["result"]

        def call(name, arguments):
            result = rpc("tools/call", {"name": name, "arguments": arguments})
            blocks = result["content"]
            if result.get("isError"):
                raise RuntimeError(f"{name}: {blocks[0]['text']}")
            return blocks

        try:
            rpc(
                "initialize",
                {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "authoring"}},
            )
            rpc("tools/list", {})
            yield call
        finally:
            server.stdin.close()
            try:
                server.wait(timeout=10)
            except subprocess.TimeoutExpired:
                server.kill()


def seed(call, size):
    ids = set()
    for i in range(size):
        title = "Board" if i < 2 else f"Board {i}"
        created = json.loads(call("design", {"op": "createDesign", "name": title})[0]["text"])
        if title == "Board":
            ids.add(created["id"])
        if i % 2:
            call("writeHtml", {"designId": created["id"], "html": "<main>Existing content</main>"})
    return ids


ICONS = [
    "search",
    "heart",
    "arrow-left",
    "arrow-right",
    "settings",
    "pause",
    "play",
    "skip-forward",
    "skip-back",
    "shuffle",
    "volume-2",
    "repeat",
    "ellipsis",
    "menu",
    "bell",
    "download",
    "upload",
    "send",
    "plus",
    "minus",
    "circle",
    "star",
    "sun",
    "moon",
]


def cases(fast):
    for name in ("Board", "Absent"):
        args = {"op": "listDesigns", "name": name}
        if fast:
            args["compact"] = True
        yield [("context", args)]
    if fast:
        yield [("catalog", {"op": "searchIcons", "library": "lucide", "names": ICONS})]
    else:
        yield [
            ("catalog", {"op": "searchIcons", "library": "lucide", "query": name, "limit": 1}) for name in ICONS
        ]


def check_results(results, expected, fast):
    for result, name, ids in zip(results[:2], ("Board", "Absent"), (expected, set())):
        rows = json.loads(result[0][0]["text"])
        assert {row["id"] for row in rows if row["name"] == name} == ids
        if fast:
            assert len(rows) == len(ids)
    if fast:
        assert json.loads(results[2][0][0]["text"]) == {"missing": []}
    else:
        for response, name in zip(results[2], ICONS, strict=True):
            hit = json.loads(response[0]["text"])[0]
            assert hit["library"] == "lucide" and hit["name"].lower() == name.replace("-", "")


def compare_reads(servers, expected, runs, count):
    batches = [list(cases(fast)) for fast in (False, True)]
    sizes = [[], []]
    samples = [[[], [], []], [[], [], []]]
    for i in range(runs + 3):
        for side in (i % 2, 1 - i % 2):
            call = servers[side]
            results = []
            for j, calls in enumerate(batches[side]):
                start = time.perf_counter_ns()
                replies = [call(*request) for request in calls]
                elapsed = (time.perf_counter_ns() - start) / 1000
                results.append(replies)
                if i == 0:
                    args = sum(count(wire(a)) for _, a in calls)
                    text = sum(count(block["text"]) for reply in replies for block in reply)
                    sizes[side].append((args, text))
                if i >= 3:
                    samples[side][j].append(elapsed)
            if i == 0:
                check_results(results, expected, side)
    for j, name in enumerate(("Two matching designs", "No matching design", "Check 24 icons")):
        row = [name]
        for side in (0, 1):
            args, text = sizes[side][j]
            row.extend((f"{args:,}", f"{text:,}", f"{statistics.median(samples[side][j]):,.1f}"))
        print(" | ".join(row))


def phone(call, fast, count):
    design = json.loads(call("design", {"op": "createDesign", "name": "Accounts"})[0]["text"])["id"]
    frame = {"preset": "iPhone 18 Pro", "name": "Accounts", "statusBar": {"tone": "dark"}}
    style = (
        "<style>main{height:100%;padding:72px 22px 40px;box-sizing:border-box;font:16px system-ui}"
        "article{height:54px;display:flex;gap:12px;align-items:center}b{margin-left:auto}</style>"
    )
    rows = [(icon, f"Account {i}", f"${i * 32}.00") for i, icon in enumerate(ICONS[:12], 1)]
    template = "<sheet-icon name='{0}' size='18'/><span>{1}</span><b>{2}</b>"
    if fast:
        data = ";".join("|".join(row) for row in rows)
        body = f"<article data-sheet-repeat='rows:{data}'>{template}</article>"
        destination = frame
    else:
        body = "".join("<article>" + template.format(*row) + "</article>" for row in rows)
        made = call("design", dict(op="createFrame", designId=design, **frame))
        destination = {"parentId": json.loads(made[0]["text"])["frameId"]}
    html = style + "<main><h1>Accounts</h1>" + body + "</main>"
    receipt, image = call("writeHtml", dict(designId=design, preview="final", html=html, **destination))
    result = json.loads(receipt["text"])
    assert result["revision"] == (1 if fast else 2) and result["finished"] and not result["warnings"]
    assert image["type"] == "image" and image["mimeType"] == "image/png"

    def read(op):
        return json.loads(call("inspect", {"op": op, "designId": design})[0]["text"])

    markup = re.sub(r' data-sheet-node="[^"]+"', "", read("getWebHTML")["html"])
    return count(html), (result["nodes"] + (0 if fast else 1), markup, read("getWebCSS")["css"], image["data"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument(
        "--tokens", action="store_true", help="count o200k_base text tokens instead of UTF-8 bytes"
    )
    parser.add_argument("--designs", type=int, default=2048)
    parser.add_argument("--runs", type=int, default=31)
    args = parser.parse_args()
    if args.designs < 3 or args.runs < 1:
        parser.error("Use at least three designs and one timed sample.")
    if args.tokens:
        import tiktoken

        encode = tiktoken.get_encoding("o200k_base").encode_ordinary

        def size(text):
            return len(encode(text))
    else:

        def size(text):
            return len(text.encode())

    with tempfile.TemporaryDirectory() as tmp:
        before, after = Path(tmp) / "before", Path(tmp) / "after"
        with serve(args.before.resolve(), before) as call:
            expected = seed(call, args.designs)
        shutil.copytree(before, after)
        print(
            f"{args.designs} designs, {args.runs} samples, {'o200k_base tokens' if args.tokens else 'UTF-8 bytes'}"
        )
        print("Case | Before args | Reply | Median µs | After args | Reply | Median µs")
        with serve(args.before.resolve(), before) as old, serve(args.after.resolve(), after) as new:
            compare_reads((old, new), expected, args.runs, size)
            original, reference = phone(old, False, size)
            compact, result = phone(new, True, size)
            assert result == reference, "The node count, HTML, CSS or full-size PNG changed"
            print(f"Phone HTML {original:,} → {compact:,}. Same {result[0]} nodes, markup, CSS and PNG.")


if __name__ == "__main__":
    main()

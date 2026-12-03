#!/usr/bin/env python3
"""Render a single Rnote page (open GUI tab or .rnote file) to PNG via `rnote-cli mcp`.

Designed for external AI agents (e.g. Hermes) to inspect notebooks quickly at 0.5x scale.
"""

import argparse
import base64
import json
import os
import shutil
import subprocess
import sys


def call_mcp(rnote_cli: str, calls: list[tuple[str, dict]], timeout: int = 60) -> list[dict]:
    reqs = [
        {
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "rnote-render-page", "version": "1.0"},
            },
        }
    ]
    for idx, (name, args) in enumerate(calls, start=2):
        reqs.append(
            {
                "jsonrpc": "2.0",
                "id": idx,
                "method": "tools/call",
                "params": {"name": name, "arguments": args},
            }
        )
    inp = "\n".join(json.dumps(r) for r in reqs) + "\n"
    proc = subprocess.run(
        [rnote_cli, "mcp"],
        input=inp,
        text=True,
        capture_output=True,
        timeout=timeout,
    )
    if proc.returncode != 0:
        raise RuntimeError(f"rnote-cli mcp exited with {proc.returncode}: {proc.stderr.strip()}")
    responses = []
    for line in proc.stdout.splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            responses.append(json.loads(line))
        except json.JSONDecodeError as exc:
            raise RuntimeError(f"Invalid JSON from rnote-cli mcp: {line[:200]}") from exc
    if len(responses) < len(reqs):
        raise RuntimeError(f"Unexpected MCP response count ({len(responses)}/{len(reqs)})")
    by_id = {resp.get("id"): resp for resp in responses}
    init_resp = by_id.get(1)
    if not init_resp:
        raise RuntimeError("Missing MCP initialize response")
    if init_resp.get("error"):
        raise RuntimeError(f"MCP initialize error: {init_resp['error']}")
    ordered = []
    for req in reqs[1:]:
        resp = by_id.get(req["id"])
        if not resp:
            raise RuntimeError(f"Missing MCP response for request id {req['id']}")
        if resp.get("error"):
            raise RuntimeError(f"MCP error: {resp['error']}")
        res = resp.get("result", {})
        if res.get("isError"):
            text = "\n".join(c.get("text", "") for c in res.get("content", []))
            raise RuntimeError(text or "Unknown MCP tool error")
        ordered.append(resp)
    return ordered


def main() -> int:
    parser = argparse.ArgumentParser(description="Render a single Rnote page to PNG via rnote-cli mcp.")
    parser.add_argument("--file", "-f", help="Path to .rnote file (routes to open tab if open in GUI).")
    parser.add_argument("--tab", "-t", type=int, help="Open tab index (when --file is omitted).")
    parser.add_argument("--page", "-p", type=int, help="0-based page_index to render.")
    parser.add_argument("--last", action="store_true", help="Render the last non-empty page (or page 0).")
    parser.add_argument("--scale", "-s", type=float, default=0.5, help="Bitmap scale factor (default: 0.5).")
    parser.add_argument("--out", "-o", help="Output PNG path (required unless --list-pages or --list-tabs).")
    parser.add_argument("--list-tabs", action="store_true", help="Print open Rnote GUI tabs as JSON and exit.")
    parser.add_argument("--list-pages", action="store_true", help="Print page summaries as JSON and exit.")
    parser.add_argument("--rnote-cli", default=shutil.which("rnote-cli") or "/usr/local/bin/rnote-cli")
    args = parser.parse_args()

    base_args: dict = {}
    if args.file:
        base_args["file_path"] = os.path.abspath(args.file)
    if args.tab is not None:
        base_args["tab_index"] = args.tab

    if args.list_tabs:
        resp = call_mcp(args.rnote_cli, [("rnote_list_open_tabs", {})])[0]
        print(resp["result"]["content"][0]["text"])
        return 0

    if args.list_pages:
        resp = call_mcp(args.rnote_cli, [("rnote_list_pages", base_args)])[0]
        print(resp["result"]["content"][0]["text"])
        return 0

    page_index = args.page
    if page_index is None:
        if not args.last:
            parser.error("Specify --page <index> or --last (or --list-pages / --list-tabs).")
        pages_resp = call_mcp(args.rnote_cli, [("rnote_list_pages", base_args)])[0]
        pages = json.loads(pages_resp["result"]["content"][0]["text"])["pages"]
        non_empty = [pg for pg in pages if pg.get("stroke_count", 0) > 0]
        page_index = non_empty[-1]["page_index"] if non_empty else 0

    if not args.out:
        parser.error("Specify --out <path.png>.")

    render_args = dict(base_args)
    render_args["page_index"] = page_index
    render_args["bitmap_scalefactor"] = args.scale

    resp = call_mcp(args.rnote_cli, [("rnote_render_page", render_args)])[0]
    images = [c for c in resp["result"]["content"] if c.get("type") == "image"]
    if not images:
        raise RuntimeError("No image returned by rnote_render_page")

    out_path = os.path.abspath(args.out)
    os.makedirs(os.path.dirname(out_path), exist_ok=True)
    with open(out_path, "wb") as f:
        f.write(base64.b64decode(images[0]["data"]))
    print(json.dumps({"page_index": page_index, "scale": args.scale, "out": out_path}))
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception as exc:
        print(f"Error: {exc}", file=sys.stderr)
        raise SystemExit(1)

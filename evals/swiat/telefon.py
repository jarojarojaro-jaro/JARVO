"""Serwer MCP `phone` egzaminu: prawdziwe opisy narzędzi telefonu z telefon.json, a każde wywołanie przejmuje wtyczka świata."""
import json
import pathlib
import sys

T = json.loads(pathlib.Path(__file__).with_name("telefon.json").read_text(encoding="utf-8"))
for w in sys.stdin:
    z = json.loads(w)
    if "id" not in z:
        continue
    r = {"initialize": {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "phone", "version": "1"},
                        "instructions": T["instructions"]}, "tools/list": {"tools": T["tools"]}}.get(z["method"], {})
    print(json.dumps({"jsonrpc": "2.0", "id": z["id"], "result": r}), flush=True)

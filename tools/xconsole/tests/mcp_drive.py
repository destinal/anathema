#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
#
# Drives xconsole_mcp.py the way an MCP client does (initialize, tools/list, tools/call over stdio) and prints every
# call and its answer, so a remote-driven boot can be run and recorded without an assistant in the loop.
#
#   mcp_drive.py STEPS.json        STEPS: [["connect", {"device": "..."}], ["wake", {}], ...]
#   mcp_drive.py - < STEPS.json
# A step ["sleep", {"s": N}] waits; ["shell", {"cmd": "..."}] runs a host command (e.g. anthem adb) and prints it.

import json
import os
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))


def main():
    steps = json.load(sys.stdin if sys.argv[1] == "-" else open(sys.argv[1]))
    srv = subprocess.Popen([sys.executable, os.path.join(HERE, "..", "xconsole_mcp.py")], stdin=subprocess.PIPE,
                           stdout=subprocess.PIPE, text=True, bufsize=1)
    n = 0

    def rpc(method, params=None):
        nonlocal n
        n += 1
        srv.stdin.write(json.dumps({"jsonrpc": "2.0", "id": n, "method": method, "params": params or {}}) + "\n")
        srv.stdin.flush()
        return json.loads(srv.stdout.readline())

    init = rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "mcp_drive"}})
    print(f"# server: {init['result']['serverInfo']}")
    srv.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n")
    tools = [t["name"] for t in rpc("tools/list")["result"]["tools"]]
    print(f"# tools: {', '.join(tools)}\n")
    failed = 0
    for name, args in steps:
        if name == "sleep":
            time.sleep(args["s"])
            continue
        if name == "shell":
            print(f"$ {args['cmd']}")
            r = subprocess.run(args["cmd"], shell=True, capture_output=True, text=True, errors="replace")
            print((r.stdout + r.stderr).rstrip() + "\n")
            continue
        t0 = time.time()
        r = rpc("tools/call", {"name": name, "arguments": args})["result"]
        text = r["content"][0]["text"]
        print(f">>> {name} {json.dumps(args)}   ({time.time() - t0:.1f} s{', ERROR' if r['isError'] else ''})")
        print(text.rstrip() + "\n")
        failed += r["isError"]
    srv.stdin.close()
    srv.wait()
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())

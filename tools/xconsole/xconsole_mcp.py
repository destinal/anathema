#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
#
# MCP server (stdio, JSON-RPC 2.0) for anathema-xboot's remote console, so an assistant can drive a boot: connect to
# a serial device or QEMU's socket, wake the loader, run commands, read logs and memory, change the command line,
# upload files and loader builds, and boot. Standard library only.
#
#   claude mcp add xconsole -- python3 /path/to/tools/xconsole/xconsole_mcp.py

import json
import os
import sys
import traceback

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import xconsole as xc  # noqa: E402

PROTOCOL = "2025-06-18"
con = None  # the open XConsole


def need():
    if con is None:
        raise xc.ConsoleError("not connected: call connect first")
    return con


def num(v):
    return int(v, 0) if isinstance(v, str) else int(v)


def t_connect(device, baud=115200, timeout=10):
    global con
    if con:
        con.close()
    con = xc.XConsole(device, int(baud), float(timeout), tty=lambda b: None)
    return f"connected to {device}"


def t_disconnect():
    global con
    if con:
        con.close()
    con = None
    return "disconnected"


def t_wake(timeout=120):
    return f"the loader stopped at: {need().wake(float(timeout))}"


def t_command(line, timeout=60):
    return need().command(line, float(timeout))


def t_state():
    c = need()
    return c.state() + "\n" + json.dumps(c.info())


def t_call(op, args=()):
    c = need()
    r = c.call(num(op), *[num(a) for a in args])
    return f"retval {r:#x} ({r})"


def t_read_log(offset=0):
    end, text = need().log(num(offset))
    return f"(log end offset {end}; pass it as offset to get only what follows)\n{text}"


def t_read_text(what):
    ops = {"report": xc.P_X_REPORT, "prevlog": xc.P_X_PREV_LOG, "bootlog": xc.P_X_BOOT_LOG, "usbmap": xc.P_X_USBMAP,
           "patches": xc.P_X_PATCHES, "watchdog": xc.P_X_WDT_INFO, "state": xc.P_X_STATE}
    if what not in ops:
        raise ValueError(f"what: one of {', '.join(ops)}")
    return need().text_of(ops[what])


def t_read_memory(address, length=256):
    length = min(num(length), 0x10000)
    a = num(address)
    return xc.hexdump(a, need().read_mem(a, length))


def t_dump_memory(address, length, file):
    data = need().read_mem(num(address), num(length))
    with open(file, "wb") as f:
        f.write(data)
    return f"{len(data)} bytes from {num(address):#x} written to {file}"


def t_write_memory(address, hex):
    data = bytes.fromhex(hex.replace(" ", ""))
    need().write_mem(num(address), data)
    return f"{len(data)} bytes written at {num(address):#x} (noted in boot.log)"


def t_read_file(path, local_file=None):
    data = need().get_file(path)
    if local_file:
        with open(local_file, "wb") as f:
            f.write(data)
        return f"{len(data)} bytes saved to {local_file}"
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError:
        return xc.hexdump(0, data[:4096]) + ("\n..." if len(data) > 4096 else "")


def t_list_files(path="\\"):
    return need().ls(path)


def t_upload_file(local_file, path):
    data = open(local_file, "rb").read()
    need().put_file(path, data)
    return f"{len(data)} bytes written to {path} on the boot volume"


def t_set_args(line=None, append=None):
    c = need()
    if line is None and append is None:
        raise ValueError("line or append is needed")
    if line is None:
        line = c.args().strip() + " " + append
    c.set_args(line)
    return "command line for this boot: " + c.args()


def t_patch(index, on):
    need().patch(num(index), bool(on))
    return need().patches()


def t_load_image(local_file):
    data = open(local_file, "rb").read()
    need().load_image(data)
    return f"{len(data)} byte image uploaded and started; it brings its own console up (wake it again)"


def t_cont(timeout=300):
    c = need()
    if not c.cont():
        return "there is no stop after this one: the loader boots now (the console closes)"
    return f"the loader stopped at: {c.wait_stop(float(timeout))}"


def t_boot():
    need().boot()
    return "booting: the loader leaves boot services and starts the kernel; the console closes"


def t_reboot():
    need().call(xc.P_REBOOT)
    return "restarting"


def t_tty_text(clear=True):
    c = need()
    text = c.u.text.decode("utf-8", "replace")
    if clear:
        c.u.text.clear()
    return text


S = lambda **p: {"type": "object", "properties": p, "required": [k for k, v in p.items() if v.pop("req", False)]}  # noqa: E731
STR = lambda d, req=False: {"type": "string", "description": d, "req": req}  # noqa: E731
NUM = lambda d, req=False: {"type": ["integer", "string"], "description": d + " (number, or a 0x string)", "req": req}  # noqa: E731

TOOLS = {
    "connect": (t_connect, "Open the line to a machine: a serial device (/dev/ttyUSB0), QEMU's unix socket, or tcp:host:port.",
                S(device=STR("device path, socket path or tcp:host:port", True), baud=NUM("baud rate, default 115200"),
                  timeout=NUM("seconds to wait for each reply, default 10"))),
    "disconnect": (t_disconnect, "Close the line.", S()),
    "wake": (t_wake, "Send the wake sequence until the loader answers, then wait until it stops at its next safe point "
                     "(start: nothing prepared yet; ready: everything prepared, boot services end next). The loader "
                     "listens all the time; start the call before or while the machine boots.",
             S(timeout=NUM("seconds, default 120"))),
    "command": (t_command, "Run one typed-console command and return its output (help lists them: md, mr32, mw32, in8, "
                           "out8, rdmsr, wrmsr, cpuid, pci, pci B:D.F, acpi, acpi SIG, memmap, vars, var, ls, cat, hd, "
                           "args, patches, patch N on|off, usbmap, dt, bootlog, log, prevlog, report, watchdog ...).",
                S(line=STR("the command line", True), timeout=NUM("seconds, default 60"))),
    "state": (t_state, "Where the loader stopped, its command line, patches, channels and whether writes are allowed.", S()),
    "call": (t_call, "A raw proxy call (m1n1 1.9.9 numbering; the loader's own from 0x8000).",
             S(op=NUM("opcode", True), args={"type": "array", "items": {"type": ["integer", "string"]}, "description": "up to 6 arguments"})),
    "read_log": (t_read_log, "The loader's log of this run (everything it printed), from an offset.", S(offset=NUM("absolute offset, default 0"))),
    "read_text": (t_read_text, "One of: report (the previous kernel run: report.txt with where the log area is), prevlog "
                               "(the previous kernel run's log from RAM), bootlog, usbmap, patches, watchdog, state.",
                  S(what=STR("report, prevlog, bootlog, usbmap, patches, watchdog or state", True))),
    "read_memory": (t_read_memory, "Hex dump of physical memory (identity mapped; at most 64 KiB). A fault is reported, never hangs.",
                    S(address=NUM("address", True), length=NUM("bytes, default 256"))),
    "dump_memory": (t_dump_memory, "Save physical memory to a local file.",
                    S(address=NUM("address", True), length=NUM("bytes", True), file=STR("local file", True))),
    "write_memory": (t_write_memory, "Write bytes to physical memory (noted in the machine's boot.log).",
                     S(address=NUM("address", True), hex=STR("bytes as hex", True))),
    "list_files": (t_list_files, "List a folder of the boot volume (the ESP).", S(path=STR("e.g. \\anathema"))),
    "read_file": (t_read_file, "Read a file of the boot volume; text is returned, binary as a hex dump unless local_file is given.",
                  S(path=STR("e.g. \\anathema\\boot.log", True), local_file=STR("save here instead"))),
    "upload_file": (t_upload_file, "Write a local file to the boot volume (noted in boot.log).",
                    S(local_file=STR("local file", True), path=STR("e.g. \\anathema\\xargs.txt", True))),
    "set_args": (t_set_args, "Replace the kernel command line for this boot only (the stick is not changed).",
                 S(line=STR("the whole command line"), append=STR("or: words to add to the current one"))),
    "patch": (t_patch, "Turn one of the loader's kernel patches on or off for this boot; returns the patch list.",
              S(index=NUM("number in the patch list, or the patch's kernel address", True), on={"type": "boolean", "req": True})),
    "load_image": (t_load_image, "Upload a local EFI image (a new anathema-xboot build) and start it in place of this one.",
                   S(local_file=STR("the .efi file", True))),
    "cont": (t_cont, "Go on to the next stop and wait for it.", S(timeout=NUM("seconds, default 300"))),
    "boot": (t_boot, "Boot now without stopping again.", S()),
    "reboot": (t_reboot, "Restart the machine.", S()),
    "tty_text": (t_tty_text, "Console text the client saw outside of replies (the loader's log lines on this line).",
                 S(clear={"type": "boolean", "description": "forget it after returning, default true"})),
}


def tool_list():
    out = []
    for name, (_fn, desc, schema) in TOOLS.items():
        out.append({"name": name, "description": desc, "inputSchema": schema})
    return out


def handle(msg):
    method = msg.get("method")
    if method == "initialize":
        return {"protocolVersion": msg.get("params", {}).get("protocolVersion", PROTOCOL),
                "capabilities": {"tools": {}}, "serverInfo": {"name": "xconsole", "version": "1"}}
    if method == "ping":
        return {}
    if method == "tools/list":
        return {"tools": tool_list()}
    if method == "tools/call":
        p = msg.get("params", {})
        name, args = p.get("name"), p.get("arguments") or {}
        if name not in TOOLS:
            return {"content": [{"type": "text", "text": f"no tool {name}"}], "isError": True}
        try:
            text = TOOLS[name][0](**args)
            return {"content": [{"type": "text", "text": text}], "isError": False}
        except Exception as e:  # the error goes back to the assistant, the server stays up
            detail = f"{type(e).__name__}: {e}"
            if not isinstance(e, (xc.ConsoleError, ValueError, OSError, TypeError)):
                detail += "\n" + traceback.format_exc()
            return {"content": [{"type": "text", "text": detail}], "isError": True}
    raise KeyError(method)


def main():
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            msg = json.loads(line)
        except json.JSONDecodeError:
            continue
        if "id" not in msg:
            continue  # a notification
        try:
            resp = {"jsonrpc": "2.0", "id": msg["id"], "result": handle(msg)}
        except KeyError as e:
            resp = {"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32601, "message": f"no method {e}"}}
        sys.stdout.write(json.dumps(resp) + "\n")
        sys.stdout.flush()


if __name__ == "__main__":
    main()

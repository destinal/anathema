#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Mains power of the test PC through a Matter smart plug (e.g. a Sonoff S61S), for unattended boot loops.

    power.py on|off [--reason TEXT]          switch (every switch is logged with time and reason)
    power.py cycle [--off-secs 120] [--reason TEXT]
    power.py poweroff [--off-secs 120]       the lab's "off": cut mains and leave the relay on. With the test
                                             PC's AC recovery off it stays off (standby ~1 W) and Wake-on-LAN brings
                                             it back (`power.py wake`). With AC recovery on it starts. On the XPS 8700
                                             31 s and 60 s were too short right after a shutdown, hence 120 s
    power.py state                           relay on/off and, if the plug measures it, power draw
    power.py power [--watch SECS]            power draw (W), voltage, current, energy
    power.py watch [--every SECS]            the lab's one sampler (labup.sh runs it): a fresh reading every few
                                             seconds without end, "plug gone since" / "plug back" once each in
                                             power.log, and reconnecting by itself. Never switches anything
    power.py commission CODE                 one time: pair the plug (11-digit code or MT:... QR text)
    power.py commission-ble CODE             same, over Bluetooth from this PC (asks for the Wi-Fi it should join)
    power.py nodes                           what the controller knows
    power.py silent [reset|N]                the "boots in a row with nothing on serial" counter
    power.py wake [--mac MAC] [--iface IF]   Wake-on-LAN magic packet (gentler than a mains cycle; needs WoL in the
                                             test PC's firmware). MAC: --mac, else power.json "mac", else the one
                                             netboot.py wrote into LAB/netboot/dnsmasq.conf. Logged like on/off.
    power.py mac MAC                         remember the test PC's MAC in power.json
    power.py hold --reason R                 forbid every power action (on/off/cycle/poweroff/wake, and bootloop)
                                             until `power.py release`; e.g. during a BIOS flash. Reading (state,
                                             power) still works. Acting past it needs --force and a --reason.
    power.py release                         lift the hold

on/off/cycle/poweroff wait up to 2 minutes for a plug that does not answer and then fail; nothing is sent before the
plug has answered a fresh read, so a command never runs late. Only one switch command runs at a time.

Runs python-matter-server (Apache-2.0, a host tool) from LAB/matter (venv + run-server.sh); starts it if it is not
up. LAB defaults to the directory above this script's lab state, see --lab. Nothing here talks to the internet
except the server's own DCL lookups.
"""

import argparse
import asyncio
import datetime
import fcntl
import json
import os
import socket
import subprocess
import sys
import time

WS_PORT = 5580
SILENT_LIMIT = 3
READ_SECS = 5  # one reading; a plug on the network answers in well under a second
RETRY_SECS = 10  # between attempts while the plug is gone
SWITCH_WAIT = 120  # how long a switch command waits for a plug that is gone
SEND_SECS = 8  # the server drops a command the plug has not taken by then, so it cannot arrive later


def lab_dir(a):
    return os.path.abspath(os.path.expanduser(a.lab or os.environ.get("XHV_LAB") or "~/xhv-lab"))


def now():
    return datetime.datetime.now().astimezone().isoformat(timespec="seconds")


def log_line(lab, text):
    os.makedirs(os.path.join(lab, "logs"), exist_ok=True)
    with open(os.path.join(lab, "logs", "power.log"), "a") as f:
        f.write(f"{now()} {text}\n")


def hold_path(lab):
    return os.path.join(lab, "state", "power-hold")


def hold_reason(lab):
    """The reason of an active hold, or None. Other lab tools (bootloop.py) read the same file."""
    try:
        return open(hold_path(lab)).read().strip() or "held"
    except OSError:
        return None


POST_SECS = 60


def started_path(lab):
    return os.path.join(lab, "state", "last-start")


def mark_started(lab, how):
    os.makedirs(os.path.dirname(started_path(lab)), exist_ok=True)
    open(started_path(lab), "w").write(f"{time.time():.0f} {how}\n")


def in_post(lab):
    """Seconds since the last wake/on/cycle if that was under POST_SECS ago, else None. A mains cut while the PC is
    still in POST makes the Dell report a "CPU overclocking failure" on the next start and drop its settings."""
    try:
        t = float(open(started_path(lab)).read().split()[0])
    except (OSError, ValueError, IndexError):
        return None
    d = time.time() - t
    return d if 0 <= d < POST_SECS else None


def silent_path(lab):
    return os.path.join(lab, "state", "silent-boots")


def silent_count(lab):
    try:
        return int(open(silent_path(lab)).read().strip() or 0)
    except (OSError, ValueError):
        return 0


def set_silent(lab, n):
    os.makedirs(os.path.dirname(silent_path(lab)), exist_ok=True)
    with open(silent_path(lab), "w") as f:
        f.write(f"{n}\n")


def config(lab):
    try:
        return json.load(open(os.path.join(lab, "power.json")))
    except OSError:
        return {}


def save_config(lab, cfg):
    with open(os.path.join(lab, "power.json"), "w") as f:
        json.dump(cfg, f, indent=1)


def default_iface():
    r = subprocess.run(["ip", "route", "show", "default"], capture_output=True, text=True).stdout.split()
    return r[r.index("dev") + 1] if "dev" in r else "eth0"


def dnsmasq_mac(lab):
    try:
        for l in open(os.path.join(lab, "netboot", "dnsmasq.conf")):
            if l.startswith("dhcp-host="):
                return l.split("=", 1)[1].split(",")[0].strip()
    except OSError:
        pass
    return None


def wake(mac, iface):
    """Wake-on-LAN: 6 x 0xff then the MAC 16 times, as a UDP broadcast on the interface's own subnet (no root
    needed: the subnet broadcast leaves through that interface by itself)."""
    import socket
    m = bytes.fromhex(mac.replace(":", "").replace("-", ""))
    if len(m) != 6:
        sys.exit(f"bad MAC {mac!r}")
    pkt = b"\xff" * 6 + m * 16
    out = subprocess.run(["ip", "-4", "-o", "addr", "show", "dev", iface], capture_output=True, text=True).stdout.split()
    dest = out[out.index("brd") + 1] if "brd" in out else "255.255.255.255"
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_BROADCAST, 1)
    for _ in range(3):
        s.sendto(pkt, (dest, 9))
        time.sleep(0.2)
    s.close()
    return dest


def server_up():
    try:
        socket.create_connection(("127.0.0.1", WS_PORT), 0.5).close()
        return True
    except OSError:
        return False


def ensure_server(lab, ble=False):
    if server_up() and not ble:
        return
    mdir = os.path.join(lab, "matter")
    run = os.path.join(os.path.dirname(os.path.abspath(__file__)), "matter-server.sh")
    if not os.path.exists(os.path.join(mdir, "venv", "bin", "matter-server")):
        sys.exit(f"no matter server installed in {mdir}: run {os.path.dirname(run)}/matter-setup.sh")
    if server_up() and ble:
        # BLE commissioning needs the server started with the Bluetooth adapter
        pid = int(open(os.path.join(mdir, "server.pid")).read())
        # the server runs in its own session (bwrap + python): stop the whole group, then wait for the port
        try:
            os.killpg(pid, 15)
        except ProcessLookupError:
            pass
        for _ in range(20):
            if not server_up():
                break
            time.sleep(0.5)
        if server_up():
            sys.exit("an old matter server still holds port 5580; stop it by its PID and retry")
    env = dict(os.environ, MATTER_DIR=mdir)
    # Matter needs a primary interface for its link-local advertising (else "Network is unreachable"): the one
    # with the default route unless MATTER_IF says otherwise
    if not env.get("MATTER_IF"):
        r = subprocess.run(["ip", "route", "show", "default"], capture_output=True, text=True).stdout.split()
        if "dev" in r:
            env["MATTER_IF"] = r[r.index("dev") + 1]
    if ble:
        env["MATTER_BT"] = env.get("MATTER_BT", "0")
    with open(os.path.join(mdir, "server.out"), "ab") as out:
        p = subprocess.Popen([run], stdout=out, stderr=out, env=env, start_new_session=True)
    with open(os.path.join(mdir, "server.pid"), "w") as f:
        f.write(f"{p.pid}\n")
    for _ in range(120):
        if server_up():
            return
        time.sleep(0.5)
    sys.exit("matter server did not come up (see matter/server.out)")


async def with_client(lab, fn):
    import aiohttp
    from matter_server.client import MatterClient

    async with aiohttp.ClientSession() as s:
        client = MatterClient(f"ws://127.0.0.1:{WS_PORT}/ws", s)
        await client.connect()
        ready = asyncio.Event()
        task = asyncio.create_task(client.start_listening(ready))
        await asyncio.wait_for(ready.wait(), 30)
        try:
            return await fn(client)
        finally:
            await client.disconnect()
            task.cancel()


def find_endpoint(node, cluster):
    eps = sorted({int(k.split("/")[0]) for k in node.node_data.attributes if int(k.split("/")[1]) == cluster})
    return eps[0] if eps else None


def node_of(client, cfg):
    nid = cfg.get("node")
    if nid is None:
        nodes = client.get_nodes()
        if len(nodes) != 1:
            sys.exit(f"{len(nodes)} nodes known; pick one with: power.py bind NODE")
        nid = nodes[0].node_id
    return client.get_node(nid)


def only_one(lab, name, what):
    """Holds LAB/state/NAME.lock until this process ends; exits if another process has it."""
    os.makedirs(os.path.join(lab, "state"), exist_ok=True)
    f = open(os.path.join(lab, "state", f"{name}.lock"), "a")
    try:
        fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        sys.exit(f"refused: {what} is running already")
    return f


async def relay_state(client, cfg):
    """A fresh reading of the relay from the plug itself, not the server's copy."""
    node = node_of(client, cfg)
    ep = cfg.get("endpoint") or find_endpoint(node, 6) or 1
    v = await client.read_attribute(node.node_id, f"{ep}/6/0")
    if not v or not isinstance(list(v.values())[0], bool):
        raise RuntimeError("the plug gave no relay state")
    return list(v.values())[0]


async def send_switch(client, cfg, on):
    from chip.clusters import Objects as C

    node = node_of(client, cfg)
    ep = cfg.get("endpoint") or find_endpoint(node, 6) or 1
    await client.send_device_command(node.node_id, ep, C.OnOff.Commands.On() if on else C.OnOff.Commands.Off(),
                                     interaction_timeout_ms=SEND_SECS * 1000)


async def switch(client, cfg, on, wait=SWITCH_WAIT, read=relay_state, send=send_switch):
    """Switches the relay and returns its state as read back. A plug that does not answer is waited for, up to
    `wait` seconds; then this fails. The command goes out only right after a successful fresh read."""
    end = time.monotonic() + wait
    err = None
    while True:
        try:
            await asyncio.wait_for(read(client, cfg), READ_SECS)
            if time.monotonic() > end:
                break
            try:
                await asyncio.wait_for(send(client, cfg, on), SEND_SECS + 2)
            except Exception as e:  # taken or not? the reading below tells
                err = e
            if await asyncio.wait_for(read(client, cfg), READ_SECS) == on:
                return on
        except Exception as e:
            err = e
        left = end - time.monotonic()
        if left <= 0:
            break
        await asyncio.sleep(min(2, left))
    raise SystemExit(f"NOT switched {'on' if on else 'off'}: no answer from the plug within {wait:g} s "
                     f"({type(err).__name__}: {str(err)[:100]}). Nothing is pending; read `power.py state` before "
                     "the next command")


def announced(fabric, node_id):
    """True if the plug announces itself on the network: one mDNS query for its own name, answered by the plug alone.
    None if that cannot be told."""
    try:
        from zeroconf import Zeroconf
        z = Zeroconf()
    except (ImportError, OSError):
        return None
    try:
        kind = "_matter._tcp.local."
        return z.get_service_info(kind, f"{fabric:016X}-{node_id:016X}.{kind}", 3000) is not None
    finally:
        z.close()


async def watch(client, cfg, every, log, out, read, seen=lambda: None, stop=lambda: False, retry=RETRY_SECS):
    """The sampler: a fresh reading every `every` seconds. Two failed readings in a row count as "gone"; from then on
    a new attempt every `retry` seconds, or at once when the plug announces itself again. Each attempt is a request of
    its own, for which the server looks the plug up again and sets up a new session if the old one is dead."""
    fails, since, told, was_seen = 0, None, False, None
    while not stop():
        t0 = time.monotonic()
        try:
            m = await asyncio.wait_for(read(client, cfg), READ_SECS)
            if told:
                log(f"plug back after {time.time() - since:.0f} s, switch {m['relay']} (not changed by this script)")
            fails, since, told = 0, None, False
            out(f"{now()} {fmt(m)}")
        except (ConnectionError, SystemExit):
            raise
        except Exception as e:
            if type(e).__name__ in ("ConnectionClosed", "NotConnected", "InvalidState"):
                raise ConnectionError(f"matter server: {type(e).__name__}") from e
            fails += 1
            since = since or time.time()
            out(f"{now()} read failed: {type(e).__name__}: {str(e)[:120]}")
            if fails == 2:
                told, was_seen = True, None
                log(f"plug gone since {datetime.datetime.fromtimestamp(since).astimezone().isoformat(timespec='seconds')}")
        gap = retry if told else every
        while not stop() and time.monotonic() - t0 < gap:
            if told and was_seen is not True:
                was, was_seen = was_seen, await asyncio.to_thread(seen)
                if was_seen and was is False:
                    log("plug announces itself on the network again, reading it now")
                    break
            await asyncio.sleep(min(1, max(0.01, gap - (time.monotonic() - t0))))


async def measure(client, cfg):
    node = node_of(client, cfg)
    out = {}
    ep_on = cfg.get("endpoint") or find_endpoint(node, 6) or 1
    v = await client.read_attribute(node.node_id, f"{ep_on}/6/0")
    out["relay"] = "on" if v and list(v.values())[0] else "off"
    ep = find_endpoint(node, 0x90)
    if ep is not None:
        # ElectricalPowerMeasurement: Voltage (mV), ActiveCurrent (mA), ActivePower (mW)
        r = await client.read_attribute(node.node_id, [f"{ep}/144/4", f"{ep}/144/5", f"{ep}/144/8"])
        g = lambda a: r.get(f"{ep}/144/{a}")
        if g(8) is not None:
            out["watts"] = g(8) / 1000
        if g(4) is not None:
            out["volts"] = g(4) / 1000
        if g(5) is not None:
            out["amps"] = g(5) / 1000
    ep = find_endpoint(node, 0x91)
    if ep is not None:
        r = await client.read_attribute(node.node_id, f"{ep}/145/1")
        e = list(r.values())[0] if r else None
        if isinstance(e, dict):
            # EnergyMeasurementStruct: field 0 energy (mWh)
            mwh = e.get("energy", e.get("0"))
            if mwh is not None:
                out["kwh"] = mwh / 1e6
    if len(out) == 1:
        out["note"] = "the plug exposes no Matter power measurement cluster"
    return out


def fmt(m):
    return " ".join(f"{k}={v:.3f}" if isinstance(v, float) else f"{k}={v}" for k, v in m.items())


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--lab", help="lab state directory (default $XHV_LAB)")
    ap.add_argument("--reason", default="manual")
    ap.add_argument("--force", action="store_true", help="switch on even after 3 silent boots in a row")
    ap.add_argument("--off-secs", type=float, default=120.0)
    ap.add_argument("--watch", type=float, default=0, help="state/power: keep sampling for this many seconds")
    ap.add_argument("--every", type=float, default=1.0, help="state/power --watch: seconds between samples")
    ap.add_argument("--mac")
    ap.add_argument("--iface")
    ap.add_argument("cmd")
    ap.add_argument("arg", nargs="?")
    a = ap.parse_args()
    lab = lab_dir(a)
    # the Matter client library lives in the lab's venv: run under its python
    vpy = os.path.join(lab, "matter", "venv", "bin", "python3")
    if os.path.exists(vpy) and os.path.realpath(sys.prefix) != os.path.realpath(os.path.join(lab, "matter", "venv")):
        os.execv(vpy, [vpy, os.path.abspath(__file__)] + sys.argv[1:])
    cfg = config(lab)

    if a.cmd == "silent":
        if a.arg == "reset":
            set_silent(lab, 0)
        elif a.arg is not None:
            set_silent(lab, int(a.arg))
        print(silent_count(lab))
        return
    if a.cmd == "mac":
        cfg["mac"] = a.arg.lower()
        save_config(lab, cfg)
        print(f"test PC MAC: {cfg['mac']}")
        return
    if a.cmd == "hold":
        if a.reason == "manual":
            sys.exit("hold needs --reason")
        os.makedirs(os.path.dirname(hold_path(lab)), exist_ok=True)
        open(hold_path(lab), "w").write(f"{now()} {a.reason}\n")
        log_line(lab, f"HOLD set: {a.reason}")
        print(f"power actions held: {a.reason}")
        return
    if a.cmd == "release":
        r = hold_reason(lab)
        if r and os.path.exists(hold_path(lab)):
            os.unlink(hold_path(lab))
        log_line(lab, f"HOLD released ({a.reason}); was: {r}")
        print(f"released (was: {r})")
        return
    if a.cmd in ("off", "cycle", "poweroff") and in_post(lab) is not None:
        d = in_post(lab)
        if not a.force:
            log_line(lab, f"{a.cmd} REFUSED: started {d:.0f} s ago, still in POST ({a.reason})")
            sys.exit(f"refused: the test PC was started {d:.0f} s ago and may still be in POST; a mains cut now "
                     f"upsets its firmware (Dell: 'CPU overclocking failure'). Wait {POST_SECS - d:.0f} s or --force")
        log_line(lab, f"{a.cmd} during POST ({d:.0f} s after start) with --force: {a.reason}")
    if a.cmd in ("on", "off", "cycle", "poweroff", "wake", "bind") and hold_reason(lab):
        if not a.force or a.reason == "manual":
            log_line(lab, f"{a.cmd} REFUSED by hold: {hold_reason(lab)} ({a.reason})")
            sys.exit(f"refused: power actions are held: {hold_reason(lab)}. `power.py release` when it is over, or "
                     "--force with a --reason if a human decided this one action must happen")
        log_line(lab, f"{a.cmd} PAST THE HOLD with --force: {a.reason} (hold: {hold_reason(lab)})")
    if a.cmd in ("on", "cycle", "wake") and silent_count(lab) >= SILENT_LIMIT and not a.force:
        log_line(lab, f"{a.cmd} REFUSED: {silent_count(lab)} boots in a row with nothing on serial ({a.reason})")
        sys.exit(f"refused: {silent_count(lab)} boots in a row with nothing on serial; tell the coordinator, "
                 "then use --force or `power.py silent reset` after a human looked")

    if a.cmd == "wake":
        mac = a.mac or cfg.get("mac") or dnsmasq_mac(lab)
        if not mac:
            sys.exit("no MAC: --mac, `power.py mac MAC`, or netboot.py conf/serve --mac first")
        iface = a.iface or default_iface()
        dest = wake(mac, iface)
        log_line(lab, f"wake (WoL to {mac} via {iface} {dest}) reason={a.reason!r}")
        mark_started(lab, "wake")
        print(f"magic packet for {mac} sent on {iface} to {dest}:9")
        return

    ble = a.cmd == "commission-ble"
    ensure_server(lab, ble)

    if a.cmd == "commission" or ble:
        if not a.arg:
            sys.exit("give the pairing code (11 digits or the MT:... text of the QR code)")

        async def go(c):
            if ble:
                import getpass
                ssid = input("Wi-Fi network (SSID) the plug should join: ").strip()
                pw = getpass.getpass("its password (not stored by this script): ")
                await c.set_wifi_credentials(ssid, pw)
            n = await c.commission_with_code(a.arg.strip(), network_only=not ble)
            return n.node_id

        nid = asyncio.run(with_client(lab, go))
        cfg["node"] = nid
        save_config(lab, cfg)
        log_line(lab, f"commissioned node {nid}")
        print(f"commissioned: node {nid}")
        return
    if a.cmd == "bind":
        cfg["node"] = int(a.arg)
        save_config(lab, cfg)
        return
    if a.cmd == "watch":
        lock = only_one(lab, "power-watch", "another power.py watch")  # noqa: F841 (held until exit)

        async def go(c):
            nid = node_of(c, cfg).node_id
            await watch(c, cfg, a.every, lambda t: (log_line(lab, t), print(f"{now()} {t}", flush=True)),
                        lambda t: print(t, flush=True), measure,
                        lambda: announced(c.server_info.compressed_fabric_id, nid))
        lost = False
        while True:
            try:
                ensure_server(lab)
                asyncio.run(with_client(lab, go))
            except KeyboardInterrupt:
                return
            except (Exception, SystemExit) as e:  # the server went away or is still starting
                if not lost:
                    log_line(lab, f"matter server lost: {type(e).__name__}: {str(e)[:120]}")
                lost = True
                print(f"{now()} read failed: matter server: {type(e).__name__}: {str(e)[:120]}", flush=True)
                time.sleep(5)
            else:
                lost = False
    if a.cmd in ("on", "off", "cycle", "poweroff"):
        action = only_one(lab, "power-action", "another switch command")  # noqa: F841 (held until exit)
    if a.cmd == "nodes":
        async def go(c):
            for n in c.get_nodes():
                eps = sorted({k.split("/")[0] for k in n.node_data.attributes})
                print(f"node {n.node_id} available={n.available} endpoints={','.join(eps)}")
        asyncio.run(with_client(lab, go))
        return
    if a.cmd in ("on", "off"):
        st = asyncio.run(with_client(lab, lambda c: switch(c, cfg, a.cmd == "on")))
        log_line(lab, f"{a.cmd} reason={a.reason!r} relay={'on' if st else 'off'}")
        if a.cmd == "on" and st:
            mark_started(lab, "on")
        print("on" if st else "off")
        return
    if a.cmd in ("cycle", "poweroff"):
        async def go(c):
            s1 = await switch(c, cfg, False)
            log_line(lab, f"{a.cmd}: off reason={a.reason!r} relay={'on' if s1 else 'off'}")
            await asyncio.sleep(a.off_secs)
            s2 = await switch(c, cfg, True)
            log_line(lab, f"{a.cmd}: relay on after {a.off_secs:g}s reason={a.reason!r} relay={'on' if s2 else 'off'}")
            return s2
        st = asyncio.run(with_client(lab, go))
        if st:
            # mains back: with AC recovery on or "last state" the PC may be starting now
            mark_started(lab, a.cmd)
        print("on" if st else "off")
        return
    if a.cmd in ("state", "power"):
        async def go(c):
            end = time.time() + a.watch
            while True:
                try:
                    print(f"{now()} {fmt(await measure(c, cfg))}", flush=True)
                except Exception as e:  # one lost Matter read must not end a long watch
                    if not a.watch:
                        raise
                    print(f"{now()} read failed: {type(e).__name__}: {str(e)[:120]}", flush=True)
                if time.time() >= end:
                    return
                await asyncio.sleep(a.every)
        asyncio.run(with_client(lab, go))
        return
    sys.exit(f"unknown command {a.cmd}")


if __name__ == "__main__":
    main()

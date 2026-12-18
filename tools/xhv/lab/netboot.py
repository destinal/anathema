#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
"""Lab network boot: the test PC's firmware loads xboot from this PC over PXE, xboot then fetches its payload
(kernel, KC, boot args, patch files, hypervisor settings) over TFTP and uses it only if the manifest is signed by
the lab key. The macOS system volume stays on the stick. Lab only; nothing here is on by default anywhere.

    netboot.py keygen                    the lab ed25519 key (LAB/keys/netboot.pem, never commit it)
    netboot.py pubkey                    its public half, as XHV_NETBOOT_PUBKEY for the xboot build
    netboot.py publish --loader EFI (--esp DIR | --img STICK.img) [--add NAME=PATH ...]
                                         fill LAB/tftp: BOOTX64.EFI, xhv/anathema/..., the signed manifest
    netboot.py conf --mac MAC --iface IF [--addr IP]
                                         write LAB/netboot/dnsmasq.conf (proxy DHCP + TFTP for that MAC only)
    netboot.py serve --mac MAC --iface IF [--http-port 8090]
                                         conf, then run dnsmasq in the foreground (needs root for ports 67/69/4011:
                                         it is started with sudo and drops to your user right after binding). While it
                                         runs, an nftables table `xhvlab` lets only the test PC's MAC reach UDP
                                         67/69/4011 and the lab HTTP port on IF; it is deleted when serve stops.
    netboot.py serve --mac MAC --iface IF --private 10.77.0.0/24
                                         option B: IF is a USB Ethernet adapter cabled straight to the test PC; dnsmasq
                                         is a full DHCP server for that link only (test PC at .10, no router, no DNS)
    netboot.py learn --iface IF          log PXE requests without answering anyone, to find the test PC's MAC

dnsmasq runs in proxy mode: it never hands out an address (the LAN's router keeps doing that), answers only the
test PC's MAC (`dhcp-ignore=tag:!lab`), serves no DNS (port=0) and changes nothing in this PC's network setup.
"""

import argparse
import hashlib
import os
import shutil
import subprocess
import sys
import tempfile

MAGIC = "xhv-netboot-manifest 1"
# payload files taken from the stick's \anathema: the loader's inputs, not its logs or one-shot test files
SKIP = ("boot.log", "kernel-prev.log", "update.log", "report.txt", "hwdump.txt", "usbmap-report.txt")


def lab_dir(a):
    return os.path.abspath(os.path.expanduser(a.lab or os.environ.get("XHV_LAB") or "~/xhv-lab"))


def key_path(lab):
    return os.path.join(lab, "keys", "netboot.pem")


def pubkey_hex(lab):
    der = subprocess.run(["openssl", "pkey", "-in", key_path(lab), "-pubout", "-outform", "DER"],
                         check=True, capture_output=True).stdout
    return der[-32:].hex()


def keygen(lab):
    p = key_path(lab)
    if os.path.exists(p):
        sys.exit(f"{p} exists; not replacing the lab key")
    os.makedirs(os.path.dirname(p), mode=0o700, exist_ok=True)
    old = os.umask(0o077)
    try:
        subprocess.run(["openssl", "genpkey", "-algorithm", "ed25519", "-out", p], check=True)
    finally:
        os.umask(old)
    print(pubkey_hex(lab))


def wanted(name):
    low = name.lower()
    return name.startswith("x") and "try" not in low and low not in SKIP or low == "usbmap.txt"


def collect_esp(esp):
    """{manifest name: path} for the payload files in an ESP directory."""
    out = {}
    d = os.path.join(esp, "anathema")
    for n in sorted(os.listdir(d)):
        p = os.path.join(d, n)
        if os.path.isfile(p) and wanted(n):
            out[f"anathema/{n}"] = p
    return out


def publish(lab, a):
    tftp = os.path.join(lab, "tftp")
    tmp = None
    if a.img:
        tmp = tempfile.mkdtemp(dir=lab)
        subprocess.run(["mcopy", "-s", "-n", "-i", a.img, "::/anathema", tmp], check=True)
        esp = tmp
    else:
        esp = a.esp
    files = collect_esp(esp)
    for add in a.add or []:
        name, path = add.split("=", 1)
        files[name] = path
    xhv = os.path.join(tftp, "xhv")
    shutil.rmtree(xhv, ignore_errors=True)
    os.makedirs(os.path.join(xhv, "anathema"), exist_ok=True)
    lines = [MAGIC, f"# {len(files)} files"]
    for name, path in sorted(files.items()):
        data = open(path, "rb").read()
        dst = os.path.join(xhv, name)
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        open(dst, "wb").write(data)
        lines.append(f"{hashlib.sha512(data).hexdigest()} {len(data)} {name}")
    man = os.path.join(xhv, "manifest.txt")
    open(man, "w").write("\n".join(lines) + "\n")
    subprocess.run(["openssl", "pkeyutl", "-sign", "-inkey", key_path(lab), "-rawin", "-in", man,
                    "-out", os.path.join(xhv, "manifest.sig")], check=True)
    shutil.copyfile(a.loader, os.path.join(tftp, "BOOTX64.EFI"))
    if tmp:
        shutil.rmtree(tmp)
    print(f"published {len(files)} files + BOOTX64.EFI in {tftp}")
    for l in lines[2:]:
        print("  " + l.split(" ", 1)[1])


def conf(lab, a, learn=False):
    d = os.path.join(lab, "netboot")
    os.makedirs(d, exist_ok=True)
    tftp = os.path.join(lab, "tftp")
    user = a.user or os.environ.get("SUDO_USER") or os.environ.get("USER")
    if a.private:
        net = a.private.split("/")[0].rsplit(".", 1)[0]
        rng = f"{net}.100,{net}.150,255.255.255.0,12h"
    else:
        rng = f"{a.addr},proxy" if a.addr else f"{iface_addr(a.iface)},proxy"
    c = [
        "# written by netboot.py: proxy DHCP + TFTP for ONE machine; never a DHCP server for the LAN",
        "port=0",
        f"interface={a.iface}",
        "bind-dynamic",
        f"dhcp-range={rng}",
        "log-dhcp",
        f"log-facility={os.path.join(d, 'dnsmasq.log')}",
        f"dhcp-leasefile={os.path.join(d, 'leases')}",
        f"pid-file={os.path.join(d, 'dnsmasq.pid')}",
        f"user={user}",
    ]
    if learn:
        c += ["# learn: answer nobody, only log who asks", "dhcp-ignore=tag:!nobody-here"]
    else:
        mac = a.mac.lower()
        if a.private:
            net = a.private.split("/")[0].rsplit(".", 1)[0]
            c += [
                "# option B: full DHCP on a cable to the test PC only; no gateway, no DNS server handed out",
                f"dhcp-host={mac},{net}.10,set:lab",
                "dhcp-option=option:router",
                "dhcp-option=option:dns-server",
                "dhcp-boot=tag:lab,BOOTX64.EFI",
            ]
        c += [
            f"dhcp-host={mac},set:lab" if not a.private else "# (host entry above)",
            "dhcp-ignore=tag:!lab",
            'pxe-service=tag:lab,X86-64_EFI,"Anathema lab",BOOTX64.EFI',
            "enable-tftp",
            f"tftp-root={tftp}",
            "tftp-no-blocksize" if a.no_blocksize else "# tftp block size option allowed",
        ]
    p = os.path.join(d, "dnsmasq.conf")
    open(p, "w").write("\n".join(c) + "\n")
    return p


FW_TABLE = "xhvlab"


def firewall(sudo, iface, mac, http_port, on):
    """Only the test PC's MAC may reach the lab's DHCP-proxy, TFTP and HTTP ports on IFACE, while serve runs. Our own
    table, so nothing else in this PC's rules changes; deleted on stop. (TFTP data comes back to ports the server
    picks at random; those are not touched.)"""
    if not on:
        subprocess.run(sudo + ["nft", "delete", "table", "inet", FW_TABLE], check=False)
        print(f"firewall: table inet {FW_TABLE} removed", flush=True)
        return
    rules = f"""
table inet {FW_TABLE} {{
    chain input {{
        type filter hook input priority filter - 1; policy accept;
        iifname "{iface}" udp dport {{ 67, 69, 4011 }} ether saddr != {mac.lower()} drop
        iifname "{iface}" tcp dport {http_port} ether saddr != {mac.lower()} drop
    }}
}}
"""
    subprocess.run(sudo + ["nft", "delete", "table", "inet", FW_TABLE], check=False, stderr=subprocess.DEVNULL)
    subprocess.run(sudo + ["nft", "-f", "-"], input=rules.encode(), check=True)
    print(f"firewall: table inet {FW_TABLE}: on {iface} only {mac} reaches udp 67/69/4011 and tcp {http_port}", flush=True)


def iface_addr(iface):
    out = subprocess.run(["ip", "-4", "-o", "addr", "show", "dev", iface], capture_output=True, text=True).stdout
    for tok in out.split():
        if "/" in tok and tok[0].isdigit():
            return tok.split("/")[0]
    sys.exit(f"{iface} has no IPv4 address")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--lab")
    ap.add_argument("cmd")
    ap.add_argument("--loader")
    ap.add_argument("--esp")
    ap.add_argument("--img")
    ap.add_argument("--add", action="append")
    ap.add_argument("--mac")
    ap.add_argument("--iface")
    ap.add_argument("--addr", help="this PC's address on the test PC's LAN (default: the interface's)")
    ap.add_argument("--user", help="user dnsmasq drops to (default: you)")
    ap.add_argument("--no-blocksize", action="store_true")
    ap.add_argument("--private", help="option B: a private /24 on a dedicated adapter, e.g. 10.77.0.0/24")
    ap.add_argument("--http-port", type=int, default=8090)
    ap.add_argument("--no-firewall", action="store_true", help="test rigs (namespaces) only")
    ap.add_argument("--sudo", default="sudo", help="'' when already root (e.g. in a test namespace)")
    a = ap.parse_args()
    lab = lab_dir(a)
    if a.cmd == "keygen":
        keygen(lab)
    elif a.cmd == "pubkey":
        print(pubkey_hex(lab))
    elif a.cmd == "publish":
        if not a.loader or not (a.esp or a.img):
            sys.exit("publish needs --loader and --esp or --img")
        publish(lab, a)
    elif a.cmd in ("conf", "serve", "learn"):
        if a.cmd != "learn" and not a.mac:
            sys.exit("--mac of the test PC is required (netboot.py learn finds it)")
        if not a.iface:
            sys.exit("--iface is required")
        p = conf(lab, a, learn=a.cmd == "learn")
        print(f"wrote {p}")
        if a.cmd != "conf":
            sudo = [a.sudo] if a.sudo else []
            fw = a.cmd == "serve" and not a.no_firewall
            if fw:
                firewall(sudo, a.iface, a.mac, a.http_port, True)
            cmd = sudo + ["dnsmasq", f"--conf-file={p}", "--keep-in-foreground"]
            print("$ " + " ".join(cmd), flush=True)
            try:
                subprocess.run(cmd)
            except KeyboardInterrupt:
                pass
            finally:
                if fw:
                    firewall(sudo, a.iface, a.mac, a.http_port, False)
    else:
        sys.exit(f"unknown command {a.cmd}")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Makes the signed files that src/applesig.rs is tested with, by a certificate authority of its own (openssl; its keys are thrown away).
make.py OUTDIR -> system.bin (signed as Apple signs a program of the system), developer.bin (the same program by the intermediate for Developer ID),
root.sha256 (the fingerprint of this root), and by the system's authority too:
  no-platform.bin   no platform byte
  generic.bin       its requirement is `anchor apple generic`, as an App Store app's
  der.bin           entitlements as XML and as DER
  part.bin          the CodeDirectory ends after the first page
  two.bin           a CodeDirectory with SHA-1 first, the one with SHA-256 second, its digest among the signed attributes
  two-unsigned.bin  the same, the second digest not among them
All of them are made together: the keys don't outlive a run. Nothing of Apple's is in them but the two names of its authorities."""
import hashlib, struct, subprocess, sys, tempfile
from pathlib import Path
out = Path(sys.argv[1]); t = Path(tempfile.mkdtemp())
run = lambda *a, **k: subprocess.run(["openssl", *map(str, a)], check=True, capture_output=True, **k).stdout
(t / "ca.ext").write_text("basicConstraints=critical,CA:true\n"); (t / "leaf.ext").write_text("extendedKeyUsage=codeSigning\n")
def cert(name, subject, by=None, ext="ca.ext"):
    run("req", "-new", "-newkey", "rsa:2048", "-nodes", "-keyout", t / f"{name}.key", "-out", t / f"{name}.csr", "-subj", subject, "-sha256")
    sign = ["-CA", t / f"{by}.pem", "-CAkey", t / f"{by}.key", "-CAcreateserial"] if by else ["-signkey", t / f"{name}.key"]
    run("x509", "-req", "-in", t / f"{name}.csr", *sign, "-days", 36500, "-sha256", "-extfile", t / ext, "-out", t / f"{name}.pem")
cert("root", "/C=US/O=Test/CN=Test Root")
cert("system", "/CN=Apple Code Signing Certification Authority/O=Apple Inc./C=US", "root")
cert("developer", "/CN=Developer ID Certification Authority/O=Apple Inc./C=US", "root")
(out / "root.sha256").write_bytes(hashlib.sha256(run("x509", "-in", t / "root.pem", "-outform", "DER")).digest())
be = lambda *v: struct.pack(f">{len(v)}I", *v)
blob = lambda magic, body: be(magic, 8 + len(body)) + body
IDENT = b"com.apple.test.program"
def der(tag, *body):
    b = b"".join(body); n = len(b)
    return bytes([tag]) + (bytes([n]) if n < 128 else bytes([0x81, n]) if n < 256 else struct.pack(">BH", 0x82, n)) + b
oid = lambda h: der(6, bytes.fromhex(h))
SHA256, RSA, PKCS7 = oid("608648016503040201"), oid("2a864886f70d010101"), "2a864886f70d0107"
def cms_of_two(first, second, by, listed):
    """openssl signs no attributes of one's own, so this one is put together here; who signed (issuer and number) is left empty, applesig.rs goes by the key"""
    digests = der(0x31, der(0x30, SHA256, der(4, hashlib.sha256(second if listed else first).digest())))
    attrs = der(0x30, oid("2a864886f70d010903"), der(0x31, oid(PKCS7 + "01"))) + der(0x30, oid("2a864886f70d010904"), der(0x31, der(4, hashlib.sha256(first).digest()))) + der(0x30, oid("2a864886f763640902"), digests)
    (t / "attrs").write_bytes(der(0x31, attrs))
    sig = run("dgst", "-sha256", "-sign", t / f"leaf-{by}.key", t / "attrs")
    certs = b"".join(run("x509", "-in", t / f"{c}.pem", "-outform", "DER") for c in (f"leaf-{by}", by, "root"))
    signer = der(0x30, der(2, b"\1"), der(0x30), der(0x30, SHA256), der(0xa0, attrs), der(0x30, RSA, der(5)), der(4, sig))
    data = der(0x30, der(2, b"\1"), der(0x31, der(0x30, SHA256)), der(0x30, oid(PKCS7 + "01")), der(0xa0, certs), der(0x31, signer))
    return der(0x30, oid(PKCS7 + "02"), der(0xa0, data))
for by in ("system", "developer"): cert(f"leaf-{by}", "/CN=Test Signing/O=Test/C=US", by, "leaf.ext")
def program(by, platform=27, anchor=be(3), with_der=False, covered=5000, two=None):
    expr = be(6, 2, len(IDENT)) + IDENT + bytes(-len(IDENT) % 4) + anchor
    req = blob(0xfade0c00, be(1) + expr); reqs = blob(0xfade0c01, be(1, 3, 20) + req)
    ents = blob(0xfade7171, b'<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0"><dict><key>application-identifier</key><string>com.apple.test.program</string></dict></plist>\n')
    start, size = 5000, 6000
    code = (struct.pack("<8I", 0xfeedfacf, 0x100000c, 0x80000002, 2, 1, 16, 0, 0) + struct.pack("<4I", 0x1d, 16, start, size)).ljust(start, b"p")
    pages = [hashlib.sha256(code[i:i + 4096]).digest() for i in range(0, covered, 4096)]
    special = {2: reqs, 5: ents}
    if with_der: special[7] = blob(0xfade7172, der(0x70, der(2, b"\1"), der(0xb0, der(0x30, der(12, b"application-identifier"), der(12, IDENT)))))
    slots = b"".join(hashlib.sha256(special[k]).digest() if k in special else bytes(32) for k in range(7, 0, -1))
    head = 44; hashes = head + len(IDENT) + 1 + len(slots)
    cd = blob(0xfade0c02, be(0x20001, 0, hashes, head, 7, len(pages), covered) + bytes([32, 2, platform, 12]) + be(0) + IDENT + b"\0" + slots + b"".join(pages))
    (t / "cd").write_bytes(cd)
    cms = run("cms", "-sign", "-binary", "-in", t / "cd", "-signer", t / f"leaf-{by}.pem", "-inkey", t / f"leaf-{by}.key", "-certfile", t / "chain.pem", "-md", "sha256", "-nosmimecap", "-outform", "DER")
    parts = [(0, cd), *sorted(special.items()), (0x10000, blob(0xfade0b01, cms))]
    if two:
        old = blob(0xfade0c02, be(0x20001, 0, head + len(IDENT) + 1, head, 0, 2, start) + bytes([20, 1, platform, 12]) + be(0) + IDENT + b"\0" + b"".join(hashlib.sha1(code[i:i + 4096]).digest() for i in (0, 4096)))
        parts = [(0, old), *parts[1:-1], (0x1000, cd), (0x10000, blob(0xfade0b01, cms_of_two(old, cd, by, two == "listed")))]
    o = 12 + 8 * len(parts); index = b""; body = b""
    for k, b in parts: index += be(k, o + len(body)); body += b
    sb = blob(0xfade0cc0, be(len(parts)) + index + body); assert len(sb) <= size, len(sb)
    return code + sb.ljust(size, b"\0")
chain = lambda by: (t / "chain.pem").write_text((t / f"{by}.pem").read_text() + (t / "root.pem").read_text())
chain("developer"); (out / "developer.bin").write_bytes(program("developer"))
chain("system")
for name, how in {"system": {}, "no-platform": {"platform": 0}, "generic": {"anchor": be(15)}, "der": {"with_der": True}, "part": {"covered": 4096}, "two": {"two": "listed"}, "two-unsigned": {"two": "no"}}.items():
    (out / f"{name}.bin").write_bytes(program("system", **how))
subprocess.run(["rm", "-r", str(t)])

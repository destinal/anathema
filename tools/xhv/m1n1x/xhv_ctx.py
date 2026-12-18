# SPDX-License-Identifier: MIT
"""Decodes xhv's stopped-guest context (struct Ctx in crates/anathema-xboot/src/xhv.rs; the Rust test
ctx_layout_matches_the_host_decoder pins the offsets used here)."""

import struct

SIZE = 704
GPR = ["rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15"]
SEGS = ["es", "cs", "ss", "ds", "fs", "gs", "ldtr", "tr"]
EXITS = {0: "exception or NMI", 2: "triple fault", 3: "INIT", 30: "I/O", 33: "VM entry: invalid guest state",
         48: "EPT violation", 49: "EPT misconfiguration"}


def decode(b):
    q = struct.unpack_from("<88Q", b, 0)
    if b[:8] != b"XHVCTX01":
        raise ValueError("not an xhv context (bad magic)")
    c = {"cpu": q[1], "exit_reason": q[2], "exit_qual": q[3], "guest_phys": q[4], "guest_linear": q[5]}
    c.update({n: q[6 + i] for i, n in enumerate(GPR)})
    names = ["rip", "rflags", "cr0", "cr2", "cr3", "cr4", "efer", "dr7"]
    c.update({n: q[22 + i] for i, n in enumerate(names)})
    for i, n in enumerate(SEGS):
        c[n] = dict(zip(("sel", "base", "limit", "ar"), q[30 + i * 4:34 + i * 4]))
    c["gdtr"], c["idtr"] = q[62:64], q[64:66]
    c["idt_vectoring"], c["exit_intr"] = q[66:68], q[68:70]
    c["interruptibility"], c["activity"], c["instr_len"], c["entry_ctls"], c["tsc"] = q[70:75]
    c["log_area"] = q[75:80]
    c["why"] = b[640:704].split(b"\0")[0].decode(errors="replace")
    return c


def text(c):
    r = c["exit_reason"] & 0xFFFF
    out = [f"why: {c['why']}", f"exit {c['exit_reason']:#x} ({EXITS.get(r, r)}) qual {c['exit_qual']:#x} "
           f"gpa {c['guest_phys']:#x} gla {c['guest_linear']:#x}",
           f"rip {c['rip']:#018x} rsp {c['rsp']:#018x} rflags {c['rflags']:#x}",
           f"cr0 {c['cr0']:#x} cr2 {c['cr2']:#x} cr3 {c['cr3']:#x} cr4 {c['cr4']:#x} efer {c['efer']:#x}"]
    out.append(" ".join(f"{n} {c[n]:#x}" for n in GPR[:8]))
    out.append(" ".join(f"{n} {c[n]:#x}" for n in GPR[8:]))
    out.append(" ".join(f"{n} {c[n]['sel']:#x}/{c[n]['base']:#x}/{c[n]['ar']:#x}" for n in ("cs", "ss", "ds", "tr")))
    out.append(f"gdtr {c['gdtr'][0]:#x}/{c['gdtr'][1]:#x} idtr {c['idtr'][0]:#x}/{c['idtr'][1]:#x} "
               f"idt-vectoring {c['idt_vectoring'][0]:#x}/{c['idt_vectoring'][1]:#x} "
               f"interruptibility {c['interruptibility']:#x} activity {c['activity']}")
    return "\n".join(out)

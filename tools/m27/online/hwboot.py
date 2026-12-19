"""Boot the live image read-only in qemu with a spread of PC-like devices, open a rescue shell on the serial console and run hwcheck.sh.
usage: python3 hwboot.py IMAGE VMLINUZ INITRD HWCHECK OUTLOG   (run under ~/m27/bin/slot). No target disks."""
import socket, subprocess, sys, time, shutil, tempfile, os
img, kern, ini, chk, out = sys.argv[1:6]
port = 45123
ovmf_vars = tempfile.mktemp(); shutil.copy("/usr/share/OVMF/OVMF_VARS_4M.fd", ovmf_vars)
snap = tempfile.mktemp(suffix=".qcow2")
subprocess.check_call(["qemu-img", "create", "-q", "-f", "qcow2", "-b", os.path.abspath(img), "-F", "raw", snap])
nv = tempfile.mktemp(suffix=".raw"); subprocess.check_call(["truncate", "-s", "2G", nv])
q = ["qemu-system-x86_64", "-machine", "q35,accel=kvm", "-cpu", "host", "-m", "3G", "-smp", "4", "-display", "none",
     "-serial", f"tcp:127.0.0.1:{port},server=on,wait=off", "-no-reboot",
     "-kernel", kern, "-initrd", ini,
     "-append", "boot=live noswap console=ttyS0,115200n8 systemd.unit=rescue.target systemd.setenv=SYSTEMD_SULOGIN_FORCE=1 nomodeset",
     "-device", "qemu-xhci,id=x", "-device", "usb-kbd", "-device", "usb-uas,id=uas", "-drive", f"file={nv}.uas,if=none,id=u1,format=raw", "-device", "scsi-hd,bus=uas.0,drive=u1",
     "-drive", f"file={snap},if=none,id=boot,format=qcow2,readonly=off", "-device", "usb-storage,drive=boot,bus=x.0,bootindex=1",
     "-drive", f"file={nv},if=none,id=u0,format=raw", "-device", "nvme,serial=HW0001,drive=u0",
     "-drive", f"file={nv}.sata,if=none,id=s0,format=raw", "-device", "ide-hd,drive=s0,bus=ide.0",
     "-netdev", "user,id=n0", "-device", "e1000e,netdev=n0", "-netdev", "user,id=n1", "-device", "igb,netdev=n1",
     "-netdev", "user,id=n2", "-device", "rtl8139,netdev=n2"]
[subprocess.check_call(["truncate", "-s", "1G", nv + x]) for x in (".sata", ".uas")]
p = subprocess.Popen(q)
s = None
for _ in range(50):
    try: s = socket.create_connection(("127.0.0.1", port)); break
    except OSError: time.sleep(0.2)
log = open(out, "wb"); buf = b""
def wait(tok, t=240):
    global buf
    end = time.time() + t
    while tok not in buf:
        s.settimeout(max(0.1, end - time.time()))
        try: c = s.recv(4096)
        except socket.timeout: raise SystemExit(f"timeout waiting for {tok!r}")
        if not c: raise SystemExit("guest closed")
        log.write(c); log.flush(); buf += c
    buf = buf.split(tok, 1)[1]
try:
    wait(b"continue):", 300); s.sendall(b"\n"); wait(b"# ", 60)
    s.sendall(b"stty cols 200; export PS1='HW> '\n"); wait(b"HW> ", 30)
    body = open(chk).read()
    s.sendall(b"cat > /tmp/hw.sh <<'EOFHW'\n" + body.encode() + b"\nEOFHW\n"); wait(b"HW> ", 30)
    s.sendall(b"bash /tmp/hw.sh; echo HWDONE\n"); wait(b"\nHWDONE\r\n", 600)
    s.sendall(b"dmesg | grep -iE 'nvme|ahci|xhci|e1000e|igb|8139|firmware|i8042|atkbd|FB|efifb|simple' | head -40; echo HWEND\n"); wait(b"\nHWEND\r\n", 60)
finally:
    p.kill(); [os.unlink(f) for f in (snap, nv, nv + ".sata", nv + ".uas", ovmf_vars) if os.path.exists(f)]

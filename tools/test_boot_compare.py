"""Synthetic xboot output only. Never read a developer's ESP or private logs."""

import unittest

from boot_compare import compare


VIDEO = "1920x1080 stride 2048 at 0x123450000"
BASE = f"""anathema-xboot boot log
previous boot trail: last marker 18
command line: cpus=1 boot-uuid=PRIVATE
framebuffer: {VIDEO} (passed to kernel)
gop: modes 800x600/BltOnly
leaving boot services next
"""
TRIAL = r"""anathema-xboot boot log
command line: -v cpus=4 anfb=5 serial=3 private=SECRET
framebuffer: 800x600 BltOnly, no direct framebuffer for kernel
kext collection: \anathema\xkc.bin
TEST BOOT: \anathema\xkc-try.bin (100 bytes) used once, now \anathema\xkc-tried.bin; the next boot is back on the stable file
test boot: \anathema\xargs-try.txt NOT used (cannot delete it), stable file booted
leaving boot services next
"""
REPORT = """# Anathema boot report
## Previous boot settings
xargs-try: no, xkc-try: yes
framebuffer: none passed to kernel
boot args (selected): cpus=4 anfb=5 serial=3

## How the previous run ended
Last checkpoint entered: _i386_init
## Checkpoints (boot path, roughly in order)
## Panic text
## How the previous run ended
Last checkpoint entered: _fake
"""


class BootComparison(unittest.TestCase):
    def test_compare_and_limit_output(self):
        output = compare(BASE, TRIAL.replace("\n", "\r\n"), REPORT)
        self.assertIn(VIDEO + " -> none", output)
        self.assertIn("Trial warning: BltOnly", output)
        self.assertNotIn("Baseline warning", output)
        self.assertIn("xargs-try.txt was rejected", output)
        self.assertRegex(output, r"xkc-try\s+no -> yes")
        self.assertRegex(output, r"cpus\s+1 -> 4")
        self.assertIn("_i386_init", output)
        for private in ("PRIVATE", "SECRET", "_fake", "last marker", "boot-uuid", "xkc.bin"):
            self.assertNotIn(private, output)

    def test_stale_report_suppresses_checkpoint(self):
        for old, new in (("cpus=4", "cpus=3"), ("xkc-try: yes", "xkc-try: no"),
                         ("none passed to kernel", VIDEO), (" serial=3", "")):
            with self.subTest(old=old):
                output = compare(BASE, TRIAL, REPORT.replace(old, new))
                self.assertIn("differs from trial", output)
                self.assertNotIn("_i386_init", output)

    def test_old_header_and_truncated_log(self):
        old = "# Anathema boot report\n## How the previous run ended\nLast checkpoint entered: _old"
        self.assertIn("Missing settings", compare(BASE, TRIAL, old))
        output = compare(BASE, TRIAL.split("TEST BOOT")[0], old)
        self.assertIn("incomplete", output)
        self.assertIn("Cannot verify", output)
        self.assertNotIn("_old", output)
        self.assertRegex(output, r"xkc-try\s+no -> unknown")

    def test_disabled_logging_cannot_confirm_a_checkpoint(self):
        trial = TRIAL.replace("TEST BOOT:", "LOG AREA OFF: no kernel log\nTEST BOOT:")
        output = compare(BASE, trial, REPORT)
        self.assertIn("checkpoints and reset hooks disabled", output)
        self.assertNotIn("_i386_init", output)

    def test_numeric_options_respect_the_kernel_buffer(self):
        command = "cpus=000000000004 cpus=4294967296 " + "x" * 1024 + " cpus=8"
        output = compare(BASE, BASE.replace("cpus=1", command))
        self.assertRegex(output, r"cpus\s+1 -> 4")
        self.assertIn("command line truncated", output)

    def test_direct_video_and_no_checkpoint(self):
        trial = TRIAL.replace("800x600 BltOnly, no direct framebuffer for kernel", VIDEO + " (passed to kernel)")
        report = REPORT.replace("none passed to kernel", VIDEO)
        report = report.replace("Last checkpoint entered: _i386_init", "No checkpoint was entered.")
        self.assertIn("recorded no checkpoint", compare(BASE, trial, report))

    def test_wrong_file_kind(self):
        with self.assertRaises(ValueError):
            compare(REPORT, TRIAL)
        with self.assertRaises(ValueError):
            compare(BASE, TRIAL, BASE)


if __name__ == "__main__":
    unittest.main()

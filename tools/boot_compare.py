#!/usr/bin/env python3
"""Compare selected settings from two xboot logs without printing raw boot arguments."""

import argparse
from pathlib import Path
import re


def field(lines, prefix):
    return next((line[len(prefix):].strip() for line in lines if line.startswith(prefix)), None)


def numeric_args(command):
    # Match the decimal u32 options saved by xboot's boot_context.
    values = dict.fromkeys(("cpus", "anfb", "serial"), "unset" if command is not None else "unknown")
    for token in (command or "").split():
        key, _, value = token.partition("=")
        if key in values and re.fullmatch(r"\+?[0-9]+", value):
            digits = value.lstrip("+0") or "0"
            if len(digits) <= 10 and int(digits) <= 0xffffffff:
                values[key] = digits
    return values


def framebuffer(value):
    if value == "none passed to kernel":
        return "none"
    direct = re.fullmatch(r"([0-9]+x[0-9]+ stride [0-9]+ at 0x[0-9a-f]+)(?: \(passed to kernel\))?", value or "")
    if direct:
        return direct[1]
    if value and ("BltOnly" in value or "NOT passed" in value or value.startswith("no graphics output")):
        return "none"
    return "unknown"


def read_boot(text):
    lines = text.splitlines()
    if not lines or lines[0] != "anathema-xboot boot log":
        raise ValueError("expected an xboot log")
    complete = lines[-1] == "leaving boot services next"
    command = field(lines, "command line:")
    video = field(lines, "framebuffer:")
    # The loader logs the whole string but boot_args has 1023 bytes plus a terminator.
    saved = None if command is None else command.encode()[:1023].split(b"\0", 1)[0].decode(errors="replace")
    settings = numeric_args(saved)
    settings["-v"] = "unknown" if command is None else ("yes" if "-v" in command.split() else "no")
    settings["framebuffer"] = framebuffer(video)
    warnings = []
    if not complete:
        warnings.append("missing final loader line, log may be incomplete")
    if "BltOnly" in (video or ""):
        warnings.append("BltOnly mode, no direct framebuffer for early kernel text")
    log_disabled = field(lines, "LOG AREA OFF:") is not None
    if log_disabled:
        warnings.append("kernel log, checkpoints and reset hooks disabled")
    if saved != command:
        warnings.append("kernel command line truncated")
    # The kext collection path names the stable file even when the trial was used.
    for name in ("xargs-try.txt", "xkc-try.bin"):
        path = "\\anathema\\" + name
        used = field(lines, "TEST BOOT: " + path + " (") is not None
        settings[name.split(".")[0]] = "yes" if used else ("no" if complete else "unknown")
        if field(lines, "test boot: " + path + " NOT used") is not None:
            warnings.append(name + " was rejected, stable file used")
    return settings, warnings, complete and not log_disabled


def report_summary(text, trial):
    # Stop at the next section. Kernel text further down can contain lookalike fields.
    lines = text.splitlines()
    if not lines or lines[0] != "# Anathema boot report":
        raise ValueError("expected an Anathema boot report")
    sections = {}
    section = []
    for line in lines[1:]:
        if line.startswith("## "):
            if line.startswith(("## Checkpoints", "## Panic text", "## Kernel log", "## kprintf")):
                break
            section = []
            sections[line] = section
        else:
            section.append(line)

    settings = sections.get("## Previous boot settings", [])
    saved = numeric_args(field(settings, "boot args (selected):"))
    saved["framebuffer"] = framebuffer(field(settings, "framebuffer:"))
    flags = re.fullmatch(r"(yes|no), xkc-try: (yes|no)", field(settings, "xargs-try:") or "")
    saved["xargs-try"], saved["xkc-try"] = flags.groups() if flags else ("unknown", "unknown")
    missing = [key for key in saved if "unknown" in (saved[key], trial[key])]
    changed = [key for key in saved if key not in missing and saved[key] != trial[key]]
    if changed:
        return ["Report differs from trial on " + ", ".join(changed) + ". Check for a stale report."]
    if missing:
        return ["Cannot verify report against trial. Missing settings: " + ", ".join(missing)]

    rows = ["Report settings agree with trial. Identical settings cannot identify a unique boot."]
    end = sections.get("## How the previous run ended", [])
    checkpoint = field(end, "Last checkpoint entered:")
    if "No checkpoint was entered." in end:
        rows.append("Report recorded no checkpoint.")
    elif re.fullmatch(r"_[a-zA-Z0-9_]+|after the call at kernel pa 0x[0-9a-f]+", checkpoint or ""):
        rows.append("Last checkpoint in report: " + checkpoint)
    else:
        rows.append("Last checkpoint unavailable.")
    return rows


def compare(baseline, trial, report=None):
    before, first_notes, _ = read_boot(baseline)
    after, second_notes, can_check = read_boot(trial)
    rows = ["Setting       Baseline -> Trial"]
    for key, old in before.items():
        new = after[key]
        rows.append(f"{key:<13} {old} -> {new}" if old != new else f"{key:<13} {old} (both)")
    for label, notes in (("Baseline", first_notes), ("Trial", second_notes)):
        rows.extend(f"{label} warning: {note}" for note in notes)
    if report is not None and not can_check:
        rows.append("Cannot verify report against trial. Check the trial warnings.")
    elif report is not None:
        rows.extend(report_summary(report, after))
    return "\n".join(rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path, help="reference boot.log")
    parser.add_argument("trial", type=Path, help="boot-try.log or another boot.log")
    parser.add_argument("--report", type=Path, help="report.txt written on the boot after the trial")
    args = parser.parse_args()
    try:
        report = args.report.read_text(encoding="utf-8-sig") if args.report else None
        print(compare(args.baseline.read_text(encoding="utf-8-sig"),
                      args.trial.read_text(encoding="utf-8-sig"), report))
    except (OSError, ValueError) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()

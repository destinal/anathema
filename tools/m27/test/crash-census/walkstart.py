"""walkstart.py: census_vm.py types walk.sh's line into Terminal and makes sure that the walk really began.

On a busy host Terminal is in front before its shell reads: the first keys are lost ("es/TCCDATA/walk.sh: no such file") and
the whole boot counts nothing, which once passed for "no crashes" (2026-12-23). A run that goes well keeps its clock: the line
is typed at once, as before, and the watching afterwards is part of the wait that follows anyway."""
import time


def start_walk(type_line, clear, began, note, clock=time, tries=6, within=36):
    """Returns when the line that worked had been typed (clock.monotonic()). began() is asked every 3 s; without a sign after
    `within` seconds the line is typed again. walk.sh itself refuses a second start, in case the shell had kept the first."""
    for n in range(1, tries + 1):
        if n > 1:
            clear()
        type_line()
        typed = clock.monotonic()
        while clock.monotonic() - typed < within:
            clock.sleep(3)
            if began():
                note("walk.sh started" + (f" (try {n})" if n > 1 else ""))
                return typed
        note(f"walk.sh did not start (try {n})")
    raise SystemExit("walk.sh never started: no census")

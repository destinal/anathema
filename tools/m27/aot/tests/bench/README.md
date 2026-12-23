# Speed check of translated code

58 small tests: eight CPU kernels, and one call per operation for every kind of call that crosses between translated and x86_64 code (C, variadic,
Objective-C, blocks, callbacks, structs by value, Swift witnesses, another translated image). Nanoseconds scatter by 5 to 20% on a busy computer;
instructions per operation repeat within 0.5% for most tests, so the limit is on those.

    ./build.sh OUT old=TOOL_A new=TOOL_B              # on a Mac; TOOL_x from ../../fulltrans/build.sh
    ./count.sh QEMU_PID DIR 3 'ssh ...' old new       # on the host of a macOS VM that has OUT at DIR; about 5 minutes
    ./report.py count.txt --base old --new new        # exit 1: a test is over the limit; 2: another result, or a crash
    ./guest.sh DIR 20 old new                         # in the VM: nanoseconds instead

A test fails when it needs over 5% more than before and over three times its own spread. Size and translation time of the whole system come from
../../fulltrans (the last lines of compare.py). A slower call can be right, if it was wrong before: then the pull request says which test and why.

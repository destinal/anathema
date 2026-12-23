# Whole-system translation check

Translates every arm64 program of the image (`../../r273/pipeline/aot_targets.txt`) with one m27aot commit, records what
came out, and compares two commits. It finds what the unit tests cannot: a fix for one program that makes another fail,
trap or change. It does not run anything: a program that translates the same way can still be wrong, and one that changed
is not broken by that.

    git worktree add --detach /somewhere/a COMMIT_A         # the same for B; or `git archive COMMIT tools/m27/aot`
    export FT_LIBCXX=.../libcxx/v1                          # ../rt/sdkfree/fetch-libcxx.sh
    ./build.sh /somewhere/a tool/a
    ./fulltrans.py --tool tool/a --arm ARM --targets ../../r273/pipeline/aot_targets.txt --out run/a
    ./compare.py run/a run/b                                # exit 1: new failures, traps or missing imports
    ./show.sh tool/a tool/b ARM usr/libexec/secinitd 100001234

    ./test_compare.py                                       # the comparison notices each kind of damage

ARM is the arm64 system as m27-extract leaves it (only the target programs are read). `--jobs` and `--mem` bound the work;
a stopped run goes on where it was. 27.3's 1008 programs take
about 5 minutes and 9 GB with 8 jobs on a fast 15-core computer; the biggest one alone takes 2.4 GB. Both runs should come from the same machine when times are compared; the other numbers
do not depend on it.

One line a program in `run/X/results.jsonl`:

- `exit`, `message`, `warnings`, `seconds`, `cpu`, `peak_mb`, `code_bytes`
- `unsupported`: instructions lifted as traps, by kind; `traps`: the trap calls in the code
- `resolved_indirect`: indirect branches whose target the translator found; `indirect_sites`: those that look it up at run time.
  A branch that moves from the first to the second still works if its target is a function start, else it stops the program
- `imports`: what the result binds strongly
- `lift_hash`, `bridge_hashes`, `typed`, `parts`: the lifted functions, the bridge of each import, the methods and blocks
  entered by signature, the rest of the glue. The hashes cover code bytes and the names relocations point at, taken before
  linking, so they do not depend on paths, on the runtime or on where the linker put things. `funcs/` has each function's

The results name symbols and addresses of Apple's programs: they stay out of the repository.

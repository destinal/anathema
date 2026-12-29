#!/bin/bash
# live.sh NAME [ARGS]: t/NAME against the simulated card, over a socket
cd .; S=${TMPDIR:-/var/tmp}/live.$$
nice -n 39 timeout 200 ${SVGA_MODEL:?the replay} --live "$S" > live.log 2>&1 & M=$!
for i in $(seq 100); do [ -S "$S" ] && break; kill -0 $M 2>/dev/null || break; sleep .1; done
export VK_ICD_FILENAMES=$PWD/icd.json VK_LOADER_LAYERS_DISABLE='~all~' ANASVGA_MODEL=$S
nice -n 39 timeout 120 "./$1" "${@:2}"; R=$?
kill $M 2>/dev/null; wait $M 2>/dev/null; rm -f "$S"
grep -E "refused|STOPPED" live.log | cut -c1-300 | head -5; echo "exit $R"

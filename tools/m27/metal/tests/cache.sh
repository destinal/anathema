#!/bin/bash
# cache.sh DRAWBENCH DYLIB [none]: in macOS: which files on disk the layer takes compiled pipelines from (runtime/vk.mm, cacheDir). Run it
# as root, and as a user with "none" for a program that keeps nothing on disk.
# ANATHEMA_METAL_VK names the Vulkan device. The folder it plays with is the running user's own cache of drawbench.
B=$1 L=$2 bad=0
D=$(getconf DARWIN_USER_CACHE_DIR); D=${D%/}/net.summyt.anathema.metal
export ANATHEMA_METAL=1 ANATHEMA_METAL_LOG=1; unset ANATHEMA_METAL_NO_PIPELINE_CACHE MESA_SHADER_CACHE_DISABLE
# one run, long enough for the save (a second after the last compile); a run that hangs ends after 60 s
run() { perl -e 'alarm 60; exec @ARGV' "$B" -l "$L" -n 1200 -m same 2>&1 | grep 'pipeline cache' > /tmp/cache-run.$$; K=$(sed -n 's/.*pipeline cache: \([0-9]*\) bytes.*/\1/p' /tmp/cache-run.$$); K=${K:--1}; }
ok() { if [ "$2" = 1 ]; then echo "ok   $1"; else echo "FAIL $1"; sed 's/^/     /' /tmp/cache-run.$$; bad=1; fi; }
is() { [ "$@" ] && echo 1 || echo 0; }
clean() { rm -rf "${D:?}" "${D:?}.real"; }
clean; run
if [ "$3" = none ]; then
	ok "nothing kept on disk" "$([ "$K" = 0 ] && [ ! -e "$D" ] && echo 1 || echo 0)"; exit $bad
fi
F=$(ls "$D"/drawbench-*.vkcache 2>/dev/null | head -1)
ok "a first run saves (folder 700, file 600)" "$([ -n "$F" ] && [ "$(stat -f %Lp "$D")" = 700 ] && [ "$(stat -f %Lp "$F")" = 600 ] && echo 1 || echo 0)"
run; ok "the second reads it ($K bytes)" "$(is "$K" -gt 0)"
chmod 777 "$D"; run; ok "a folder open to others is closed (now $(stat -f %Lp "$D"))" "$(is "$(stat -f %Lp "$D")" = 700)"
chmod +a "everyone allow add_file,delete_child" "$D"; run; ok "and its access list taken away" "$(is "$(ls -lde "$D" | wc -l)" -eq 1)"
chmod 666 "$F"; run; ok "a file others may write is not read ($K bytes)" "$(is "$K" -eq 0)"
run; ln "$F" "$D/other"; run; ok "nor one with a second name ($K bytes)" "$(is "$K" -eq 0)"
rm -f "$D/other"; run; printf X | dd of="$F" bs=1 seek=3000 conv=notrunc 2>/dev/null; run; ok "nor a damaged one ($K bytes)" "$(is "$K" -eq 0)"
rm -f "$F"; mkfifo -m 600 "$F"; run; ok "a pipe in its place holds nothing up ($K bytes)" "$(is "$K" -eq 0)"
run; mv "$D" "$D.real"; ln -s "$D.real" "$D"; t=$(stat -f %m "$F"); sleep 1; run; ok "a link in place of the folder: not read, not written ($K bytes)" "$([ "$K" = 0 ] && [ "$(stat -f %m "$F")" = "$t" ] && echo 1 || echo 0)"
rm -f "$D"; mv "$D.real" "$D"
if [ "$(id -u)" = 0 ]; then chown nobody "$D"; t=$(stat -f %m "$F"); run; ok "nor the folder of another user ($K bytes)" "$([ "$K" = 0 ] && [ "$(stat -f %m "$F")" = "$t" ] && echo 1 || echo 0)"; fi
clean; mkdir -p /tmp/cache-mesa.$$; MESA_SHADER_CACHE_DIR=/tmp/cache-mesa.$$ run; ok "Mesa keeps no cache of its own" "$(is "$(find /tmp/cache-mesa.$$ -type f | wc -l)" -eq 0)"
clean; rm -rf "/tmp/cache-mesa.$$" "/tmp/cache-run.$$"; exit $bad

#!/bin/sh
# collect.sh: run with sudo at the end of a census boot. Copies every crash report of this install (system and every
# user) and the crash-related unified log lines of this boot to the data disk next to it.
D=$(dirname "$0"); O="$D/out"
mkdir -p "$O/sys" "$O/user"
ls -laR /Library/Logs/DiagnosticReports > "$O/ls-sys.txt" 2>&1
cp -R -X /Library/Logs/DiagnosticReports/. "$O/sys/" 2>> "$O/errors.txt"
for u in /Users/*; do
    [ -d "$u/Library/Logs/DiagnosticReports" ] || continue
    n=$(basename "$u"); mkdir -p "$O/user/$n"
    ls -laR "$u/Library/Logs/DiagnosticReports" >> "$O/ls-user.txt" 2>&1
    cp -R -X "$u/Library/Logs/DiagnosticReports/." "$O/user/$n/" 2>> "$O/errors.txt"
done
# log show can take minutes on a busy boot; stop it after 15 minutes so the run still ends
log show --last boot --style compact --info --predicate 'eventMessage CONTAINS "crashed" OR eventMessage CONTAINS "EXC_" OR eventMessage CONTAINS "Service exited due to" OR eventMessage CONTAINS "exited with abnormal code" OR eventMessage CONTAINS[c] "jetsam" OR eventMessage CONTAINS[c] "too many corpses" OR eventMessage CONTAINS "Service only ran for" OR eventMessage CONTAINS "Fatal error" OR eventMessage CONTAINS "uncaught exception"' > "$O/log.txt" 2>&1 &
p=$!; i=0
while kill -0 $p 2>/dev/null && [ $i -lt 900 ]; do sleep 1; i=$((i+1)); done
kill $p 2>/dev/null && echo "log show timed out after $i s" >> "$O/errors.txt"
wait $p
r=$?
# the last lines each crashed program logged (an assertion or exception text is often only there); 12 programs at most
mkdir -p "$O/ctx"
find /Library/Logs/DiagnosticReports /Users/*/Library/Logs/DiagnosticReports -name '*.ips' 2>/dev/null |
    sed -E 's|.*/||; s/-[0-9]{4}-[0-9]{2}-[0-9]{2}-[0-9]{6}.*//' | sort | uniq -c | sort -rn | head -12 |
    while read -r c p; do
        log show --last boot --style compact --info --debug --predicate "process == \"$p\"" 2>/dev/null | tail -60 > "$O/ctx/$p.txt"
    done
# and always these, whose failures leave no report (no panel, screencapture's rc=1)
for p in screencapture screencaptureui; do
    log show --last boot --style compact --info --debug --predicate "process == \"$p\"" 2>/dev/null | tail -60 > "$O/ctx/$p.txt"
done
# the menu-bar popovers (network, Control Center, clock) are ControlCenter's; keep what it and its hosts say, not only the end
for p in ControlCenter NotificationCenter chronod; do
    log show --last boot --style compact --info --predicate "process == \"$p\"" 2>/dev/null | tail -4000 > "$O/ctx/$p.txt"
done
echo "log-rc=$r lines=$(wc -l < "$O/log.txt") seconds=$i" > "$O/done.txt"
sync

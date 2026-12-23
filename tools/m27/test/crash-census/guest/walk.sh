#!/bin/sh
# walk.sh [IDLE2]: the census app walk, typed into Terminal by census_vm.py right after `sudo -v`. Opens the standard
# apps one after the other, gives each time to settle, quits it again (not Finder), idles IDLE2 seconds, then runs
# collect.sh with sudo and shuts the guest down. Nothing has to be typed after the start: a first-run window (Spotlight's
# welcome, a crash dialog) can take the keyboard focus at any time. The host clicks Control Center, Notification Center
# and the widgets while this runs (walk.txt has the times).
D=$(dirname "$0"); L="$D/walk.txt"; IDLE2=${1:-300}
# once only: census_vm.py types the line again when it sees no start, and a slow shell may have kept the first one
mkdir "$D/walk.began" 2>/dev/null || exit 0
# the sudo ticket for collect.sh and shutdown, from the password census_vm.py left on the data disk
sudo -S -v < "$D/pw" 2>/dev/null; rc=$?; rm -f "$D/pw"
caffeinate -d -i -t 7200 &
# keep the sudo ticket of this terminal fresh for the collection at the end
( while sleep 60; do sudo -n -v 2>/dev/null; done ) &
keep=$!
log() { echo "$(date +%T) $*" >> "$L"; }
app() { # app NAME [URL-or-file] [SECONDS]
    log "open $1"
    if [ -n "$2" ]; then open -a "$1" "$2"; else open -a "$1"; fi || log "open failed $1 rc=$?"
    sleep "${3:-40}"
    [ "$1" = Finder ] || osascript -e "tell application \"$1\" to quit" >/dev/null 2>&1 || log "quit failed $1"
    sleep 5
}
log "walk start (sudo rc=$rc)"
printf 'crash census test document\n' > "$HOME/Documents/crash-census.txt"
app Finder
app Safari https://example.com
app TextEdit "$HOME/Documents/crash-census.txt"
app Notes
app Calendar
app "System Settings"
app Music
app Photos
app Maps
app Weather
# App Store stays longer: census_vm.py looks for its welcome sheet and clicks Continue
app "App Store" "" 90
# into the home folder first (a write by screencapture to the FAT disk is a different question), stderr kept
if screencapture -x "$HOME/crash-census-shot.png" 2> "$D/screencapture.err"; then log "screencapture ok"
else log "screencapture failed rc=$? $(head -c 300 "$D/screencapture.err" | tr '\n' ' ')"; fi
[ -f "$HOME/crash-census-shot.png" ] && cp "$HOME/crash-census-shot.png" "$D/screencapture.png"
log "walk end, idle $IDLE2 s"
sleep "$IDLE2"
log "collect"
sudo -n sh "$D/collect.sh" || log "collect failed rc=$?"
kill $keep
log "done"
sync
sudo -n shutdown -h now

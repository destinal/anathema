#!/bin/bash
# xe-report.sh: a report about the picture on Intel Xe graphics (AnathemaXe), for the people who write the driver. Start it in Terminal, in macOS, as the user
# who is logged in:  bash xe-report.sh
# It asks for a few things to do (change the resolution, drag a window), then writes ONE text file to the desktop. It sends nothing and changes no setting.
# Serial numbers, hardware addresses, network addresses, UUIDs, user names, computer names and Wi-Fi names are replaced before the file is written.
set -u; umask 077; export LC_ALL=C PATH=/usr/bin:/bin:/usr/sbin:/sbin
T=; kid=; part=
say() { printf '%s\n' "$*"; }
clean() {
	trap '' INT TERM HUP
	[ -z "$kid" ] || { kill "$kid" 2>/dev/null; wait "$kid" 2>/dev/null; }
	[ -z "$part" ] || rm -f "$part"
	case $T in */xe-report.*) rm -rf "$T";; esac
}
trap clean EXIT
trap 'say; say "Stopped. Nothing was kept and nothing was sent."; exit 130' INT TERM HUP
die() { say "$*"; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }
waitfor() { printf '%s' "$1"; read -r ans </dev/tty || die "No keyboard: start it in a Terminal window."; }
count() { local n=$1; while [ "$n" -gt 0 ]; do printf '\r   %3d s left ' "$n"; sleep 1; n=$((n - 1)); [ $((n % 60)) != 0 ] || sudo -n -v 2>/dev/null; done; printf '\r                \r'; }
head_() { printf '\n===== %s =====\n' "$1" >> "$T/raw"; }
# run TITLE TOOL ARGUMENTS...: the output goes into the report. A tool that isn't there, or one that fails, is a line in the report and not the end
run() {
	local title=$1 tool=$2 rc=0; head_ "$title"
	[ "$tool" != sudo ] || tool=$3
	if ! have "$tool"; then say "(not there: $tool)" >> "$T/raw"; say "   $tool isn't there: left out, the report says so"; return 0; fi
	shift; "$@" >> "$T/raw" 2>"$T/err" || rc=$?
	[ $rc = 0 ] || { say "($tool ended with $rc: $(sed -n 1,2p "$T/err"))" >> "$T/raw"; }
}

[ "$(uname -s)" = Darwin ] || die "This is for macOS."
[ "$(id -u)" != 0 ] || die "Start it as yourself, without sudo. It asks for the password when it needs it."
for t in sed awk grep mktemp sudo ps date sort; do have $t || die "It can't work without $t, which isn't there. Nothing was written."; done
T=$(mktemp -d "${TMPDIR:-/tmp}/xe-report.XXXXXX") || die "No temporary folder."
: > "$T/raw"

say "This writes a report about the graphics to your desktop. It takes about 6 minutes."
say "It sends nothing. Ctrl-C stops it at any time, and then nothing is kept."
say "macOS's log and WindowServer's numbers need an administrator's password:"
sudo -v </dev/tty || die "Without the password there is no report. Nothing was written."
wsp() { ps -axo pid=,comm= | awk '$2 ~ /\/WindowServer$/ { print $1; exit }'; }
W=$(wsp); [ -n "$W" ] || die "WindowServer isn't running?"

# ---- what is installed, and does it belong together ----
mark=$(sudo -n lsof -p "$W" 2>/dev/null | grep -oE 'AnathemaMetal-[0-9a-f]{16}' | sort -u | tr '\n' ' ')
head_ "versions"
{
	say "report 1, $(date -u '+%Y-%m-%d %H:%M UTC')"; sw_vers; sysctl -n machdep.cpu.brand_string; say "boot arguments: $(sysctl -n kern.bootargs)"; uptime
	say "layer used by WindowServer: ${mark:-none (the processor draws the desktop)}"
	say "layers installed: $(ls -d /System/Library/Extensions/AnathemaMetal-*.bundle 2>/dev/null | sed 's#.*/##' | tr '\n' ' ')"
	kmutil showloaded 2>/dev/null | grep -i anathema
} >> "$T/raw" 2>&1
run "graphics" system_profiler SPDisplaysDataType
if [ "$(ioreg -r -c AnathemaXe 2>/dev/null | grep -c AnathemaXe)" = 0 ]; then say "Note: AnathemaXe doesn't drive a graphics chip here. The report says so; the steps are the same."; say "(AnathemaXe has no device)" >> "$T/raw"; fi
waitfor "Was screen recording, screen sharing or a second display on since the start? [y/n] "; head_ "asked: recording, sharing or a second display since the start"; say "$ans" >> "$T/raw"

# ---- 1: the resolution ----
say; say "1. Open System Settings > Displays. Change the resolution from 1366 x 768 to 1280 x 720 and back to 1366 x 768."
waitfor "   Then press Return here. "
say "   Now use the Mac as usual for 2 minutes: open windows, scroll, move them."
count "${XE_REPORT_USE:-120}"

# ---- 2: dragging a window ----
# the counters of WindowServer's own connection to the driver. What other programs are open is nobody's business: they are only "another program"
xe() {
	head_ "AnathemaXe $1"; { say "WindowServer's processor time: $(ps -o cputime= -p "$W")"; date '+%T'; } >> "$T/raw"
	have ioreg || { say "(not there: ioreg)" >> "$T/raw"; return 0; }
	ioreg -r -c AnathemaXe -l -w0 2>/dev/null | awk '
		/"AnathemaXeCalls"|"IOUserClientCreator"/ && !/WindowServer/ { sub(/= ".*/, "= \"another program\""); }
		/"(AnathemaXe|anathema)|"IOUserClientCreator"|<class / { print }' >> "$T/raw"
}
say; say "2. Put a window in the middle of the screen. After Return, drag it around by its title bar without a break until you hear a beep (15 s)."
waitfor "   Press Return, then drag. "; sleep 2; xe "before dragging"; sleep "${XE_REPORT_DRAG:-15}"; xe "after dragging"; printf '\a'
# spindump writes down every program that runs, whatever it is asked for. Kept: WindowServer's part, and the first lines without other programs' names, language and country
onlyws() {
	awk '/^Process: / { keep = ($2 == "WindowServer"); body = 1 }
		/^(Launchd |Preferred |Country )/ { skip = 1 } /^-----/ { skip = 0 }
		body ? keep : !skip'
}
say; say "3. The same once more, a little longer: this time macOS looks at what WindowServer does."
waitfor "   Press Return, then drag until the beep. "; sleep 2
if have spindump; then
	sudo -n spindump "$W" 5 10 -file "$T/spin" >/dev/null 2>"$T/err" & kid=$!; wait $kid; rc=$?; kid=
	head_ "spindump of WindowServer, 5 s"; if [ $rc = 0 ]; then sudo -n cat "$T/spin" | onlyws >> "$T/raw"; else say "(spindump ended with $rc: $(sed -n 1,2p "$T/err"))" >> "$T/raw"; fi
else head_ "spindump of WindowServer, 5 s"; say "(not there: spindump)" >> "$T/raw"; say "   spindump isn't there: left out, the report says so"; fi
printf '\a'

# ---- the log of this start ----
say; say "Thank you, that was all. Reading macOS's log, up to 2 minutes ..."
[ "$(wsp)" = "$W" ] || { head_ "note"; say "WindowServer was started anew during the report" >> "$T/raw"; }
run "the Metal layer in WindowServer, this start" sudo log show --last boot --info --predicate 'subsystem == "net.summyt.anathema" AND process == "WindowServer"'
run "the drivers in the kernel, this start" sudo log show --last boot --predicate 'process == "kernel" AND eventMessage CONTAINS "Anathema"'

# ---- private things out ----
# words TAB replacement, one a line; found on this Mac, so they're replaced wherever they stand
{
	id -un | sed 's/$/	<user>/'; id -F 2>/dev/null | sed 's/$/	<user>/'; id -F 2>/dev/null | tr ' ' '\n' | sed 's/$/	<user>/'
	ls /Users 2>/dev/null | grep -vE '^(Shared|Guest|\..*)$' | sed 's/$/	<user>/'
	for n in ComputerName LocalHostName HostName; do scutil --get $n 2>/dev/null | sed 's/$/	<computer>/'; done; hostname -s | sed 's/$/	<computer>/'
	ioreg -l -w0 2>/dev/null | grep -E '"(IOPlatformSerialNumber|serial-number|board-serial-number|Serial Number|USB Serial Number|kUSBSerialNumberString|IOPlatformUUID|system-id)" = "' | sed -E 's/.*= "([^"]*)".*/\1	<serial>/'
	for i in $(networksetup -listallhardwareports 2>/dev/null | sed -n 's/^Device: //p'); do networksetup -listpreferredwirelessnetworks "$i" 2>/dev/null | sed -n '2,$p' | sed -E 's/^[[:space:]]*//; s/$/	<network>/'; done
	sudo -n wdutil info 2>/dev/null | sed -n 's/^ *SSID *: *//p' | grep -v '^None$' | sed 's/$/	<network>/'
} 2>/dev/null | awk -F'\t' 'length($1) > 1 && !seen[$1]++ { print length($1) "\t" $0 }' | sort -rn | sed 's/^[0-9]*	//' > "$T/words"
hide() {
	awk -F'\t' -v words="$T/words" '
	BEGIN { ours = "net.summyt.anathema.metal windowserver anathemaxe anathemafb anathemaaccel kernel surface"
		while ((getline l < words) > 0) { split(l, p, "\t"); n++; w[n] = tolower(p[1]); by[n] = p[2]; any[n] = length(p[1]) > 5 && !index(ours, w[n]) } }
	{	line = $0
		for (i = 1; i <= n; i++) {
			low = tolower(line); if (!index(low, w[i])) continue
			out = ""; prev = ""
			while (at = index(low, w[i])) {
				len = length(w[i]); before = at > 1 ? substr(low, at - 1, 1) : prev; after = substr(low, at + len, 1)
				hit = any[i] || (before !~ /[a-z0-9]/ && after !~ /[a-z0-9]/)
				out = out substr(line, 1, at - 1) (hit ? by[i] : substr(line, at, len)); prev = substr(low, at + len - 1, 1)
				line = substr(line, at + len); low = substr(low, at + len) }
			line = out line }
		print line }' |
	sed -E -e 's/([0-9A-Fa-f]{1,2}[:-]){5}[0-9A-Fa-f]{1,2}/<address>/g' \
		-e 's/[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}/<uuid>/g' \
		-e 's/[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+\.[A-Za-z0-9.-]+/<mail>/g' -e 's#/Users/[^/ "]+#/Users/<user>#g' \
		-e 's/(fe80|fd[0-9a-f]{2}|2[0-9a-f]{3})(:[0-9a-f]{0,4}){3,7}/<address>/g' \
		-e 's/(^|[^0-9.])(10|127|169|172|192)(\.[0-9]{1,3}){3}($|[^0-9.])/\1<address>\4/g' \
		-e 's/([Ss]erial[ _-]?[Nn]umber[^:=]*[:=] *)[^ ].*/\1<serial>/; s/(SSID *[:=] *).*/\1<network>/'
}
D=$HOME/Desktop; [ -d "$D" ] && [ -w "$D" ] || D=$HOME
F=$D/xe-report-$(date +%m%d-%H%M%S).txt; part=$F.part
hide < "$T/raw" > "$part" || die "The report couldn't be written to $D."
# looked at once more: a word that's still there means no report. Short words count only as whole words, as above
left=$(hide < "$part" | diff "$part" - | grep -c '^<'); [ "$left" = 0 ] || die "$left lines still hold something private after the filter. No report was written. Please tell us just this line."
mv "$part" "$F" || die "The report couldn't be written to $D."; part=

say; say "The report: $F"; say "What is in it:"
awk '/^===== / { if (t) printf "   %6d lines  %s\n", n, t; t = $0; gsub(/=====/, "", t); n = 0; next } { n++ } END { printf "   %6d lines  %s\n", n, t }' "$F"
say "In short:"
say "   layer in use:                            ${mark:-none (the processor draws the desktop)}"
say "   surfaces shown from video memory:        $(grep -c 'shown from video memory from now on' "$F")"
say "   refused for want of a place (0xe00002be): $(grep -c 'op 1 for surface .*0xe00002be' "$F")   (0 is right)"
say "Replaced: $(grep -oE '<(user|computer|serial|address|uuid|mail|network)>' "$F" | sort | uniq -c | awk '{ printf "%s%s %s", s, $1, $2; s = ", " } END { if (!NR) printf "nothing was there" }')"
say; say "Nothing was sent. Read it before you pass it on:  open -e '$F'"

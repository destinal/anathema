#!/bin/sh
# A light profile on a running macOS 27, as root: lite-apply.sh [--undo] lite-test|lite [LIST] [USER]
# Switches the jobs of LIST (default lite.list beside this script) off with `launchctl disable`, sets its preferences
# with `defaults write`, and says what to restart. --undo enables the jobs again and deletes the preferences.
# `anathema-media m27-profile` applies the same list to a disk that isn't running. Opt-in only: `lite` switches
# security daemons and crash reports off (docs/lite-profile.md).
set -u
UNDO=0; [ "${1:-}" = --undo ] && { UNDO=1; shift; }
P=${1:-}; case $P in lite-test) WANT=test ;; lite) WANT=lite ;; *) sed -n 2,6p "$0" >&2; exit 2 ;; esac
LIST=${2:-$(dirname "$0")/lite.list}
U=${3:-$(/usr/bin/id -un 501 2>/dev/null)}
[ -r "$LIST" ] || { echo "lite-apply: no list $LIST" >&2; exit 2; }
[ "$(/usr/bin/id -u)" = 0 ] || { echo "lite-apply: run as root" >&2; exit 2; }
ID=$(/usr/bin/id -u "$U") || exit 2
HOME_U=$(/usr/bin/dscl . -read "/Users/$U" NFSHomeDirectory | /usr/bin/awk '{print $2}')
as() { if [ "$dom" = user ]; then /usr/bin/sudo -u "$U" "$@"; else "$@"; fi; }
VERB=disable; [ $UNDO = 1 ] && VERB=enable
# strip comments, keep fields
/usr/bin/sed -e 's/#.*//' "$LIST" | while read -r from kind dom a b c d; do
	[ -n "${from:-}" ] || continue
	case $from in test) ;; lite) [ $WANT = lite ] || continue ;; *) echo "bad profile word: $from" >&2; continue ;; esac
	case $dom in system|user) ;; *) echo "bad domain: $dom" >&2; continue ;; esac
	case $kind in
	off)
		if [ "$dom" = system ]; then t=system/$a; else t=gui/$ID/$a; /bin/launchctl $VERB "user/$ID/$a" 2>/dev/null; fi
		/bin/launchctl $VERB "$t" || echo "launchctl failed: $t" >&2 ;;
	pref)
		# a=DOMAIN b=KEY c=TYPE d=VALUE
		f=/Library/Preferences/$a; [ "$dom" = user ] && f=$HOME_U$f
		if [ $UNDO = 1 ]; then as /usr/bin/defaults delete "$f" "$b" 2>/dev/null; continue; fi
		# array: "empty", or strings joined by commas
		if [ "$c" != array ]; then set -- "$d"; elif [ "$d" = empty ]; then set --; else IFS=,; set -- $d; unset IFS; fi
		as /usr/bin/defaults write "$f" "$b" "-$c" "$@" || echo "defaults failed: $f $b" >&2 ;;
	*) echo "unknown line kind: $kind" >&2 ;;
	esac
done
echo "lite-apply: $P $([ $UNDO = 1 ] && echo undone || echo applied) for user $U. Restart for all of it to take effect."

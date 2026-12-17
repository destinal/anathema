#!/bin/sh
# The lite profile on a running macOS 27 (as root, e.g. over adb): lite-apply.sh [--undo] [LIST] [USER]
# Switches the jobs of LIST (default lite.list beside this script) off with `launchctl disable`, sets its preferences
# with `defaults write`, and says what to restart. --undo enables the jobs again and deletes the preferences.
# The same list is applied offline by `anathema-media m27-vm TREE --kind desktop --profile LIST` (92-vm-images.sh
# with M27_PROFILE=lite). Opt-in only: the profile switches security daemons off (see docs/lite-profile.md).
set -u
UNDO=0; [ "${1:-}" = --undo ] && { UNDO=1; shift; }
LIST=${1:-$(dirname "$0")/lite.list}
U=${2:-$(/usr/bin/id -un 501 2>/dev/null)}
[ -r "$LIST" ] || { echo "lite-apply: no list $LIST" >&2; exit 2; }
[ "$(/usr/bin/id -u)" = 0 ] || { echo "lite-apply: run as root" >&2; exit 2; }
UID501=$(/usr/bin/id -u "$U") || exit 2
HOME_U=$(/usr/bin/dscl . -read "/Users/$U" NFSHomeDirectory | /usr/bin/awk '{print $2}')
# strip comments, keep fields
/usr/bin/sed -e 's/#.*//' "$LIST" | while read -r kind dom a b c d; do
	[ -n "${kind:-}" ] || continue
	case $kind in
	off)
		case $dom in system) t=system/$a ;; user) t=gui/$UID501/$a ;; *) echo "bad domain: $dom" >&2; continue ;; esac
		if [ $UNDO = 1 ]; then /bin/launchctl enable "$t"; else /bin/launchctl disable "$t"; fi || echo "launchctl failed: $t" >&2
		[ "$dom" = user ] && { if [ $UNDO = 1 ]; then /bin/launchctl enable "user/$UID501/$a"; else /bin/launchctl disable "user/$UID501/$a"; fi; } 2>/dev/null
		;;
	pref)
		# pref system|user DOMAIN KEY TYPE VALUE  (a=DOMAIN b=KEY c=TYPE d=VALUE)
		case $dom in
		system) f=/Library/Preferences/$a ;;
		user) f=$HOME_U/Library/Preferences/$a ;;
		*) echo "bad pref target: $dom" >&2; continue ;;
		esac
		if [ $UNDO = 1 ]; then
			if [ "$dom" = user ]; then /usr/bin/sudo -u "$U" /usr/bin/defaults delete "$f" "$b" 2>/dev/null; else /usr/bin/defaults delete "$f" "$b" 2>/dev/null; fi
		else
			# array: "empty", or strings joined by commas
			if [ "$c" = array ]; then
				[ "$d" = empty ] && set -- || { IFS=,; set -- $d; unset IFS; }
			else
				set -- "$d"
			fi
			if [ "$dom" = user ]; then /usr/bin/sudo -u "$U" /usr/bin/defaults write "$f" "$b" "-$c" "$@"; else /usr/bin/defaults write "$f" "$b" "-$c" "$@"; fi || echo "defaults failed: $f $b" >&2
		fi
		;;
	*) echo "unknown line kind: $kind" >&2 ;;
	esac
done
echo "lite-apply: done ($([ $UNDO = 1 ] && echo undone || echo applied) from $LIST for user $U). Restart for all of it to take effect."

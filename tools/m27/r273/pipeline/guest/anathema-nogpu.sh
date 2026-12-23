#!/bin/sh
# anathema-nogpu: right drawing without a Metal device. Run by anathema-bootfix at boot (root, for the system's own jobs)
# and by the agent com.anathema.nogpu at the start of every login, because a login does not take over the system's
# environment. launchd takes nothing into a login's domain until its own start is done (45 s in a loaded 4 GB vm), so
# Finder, Dock and apps that loginwindow reopens start without it: a reopened Safari loses layers until it is started again.
#
# Without a Metal device QuartzCore draws IOSurface contexts on the processor, and that path puts two or more
# transparency layers drawn in one batch in the wrong place: they vanish (text or images in opacity groups on every web
# page in Safari). An Intel Mac always has Metal, so it never takes that path. CA_DISABLE_ASYNC=1 sends each drawing
# operation alone. It costs speed, so only where Metal itself says there is no device: status 1, not a failed check.
PATH=/usr/bin:/bin:/usr/sbin:/sbin
F=/var/run/anathema-metal.status
s=$(cat $F 2>/dev/null) || {
	/usr/local/sbin/anathema-metalcheck
	s=$?
	# only an answer is kept: after a check that failed, the login asks again
	case "$(id -u) $s" in "0 0" | "0 1") echo $s > $F ;; esac
}
[ "$s" = 1 ] || exit 0
# An app's own XPC services (com.apple.WebKit.GPU draws Safari's pages) get nothing of launchd's environment; libxpc hands
# them the app's variables that start with __XPC_, without that prefix.
launchctl setenv CA_DISABLE_ASYNC 1
launchctl setenv __XPC_CA_DISABLE_ASYNC 1

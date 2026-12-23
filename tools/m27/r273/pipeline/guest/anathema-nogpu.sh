#!/bin/sh
# anathema-nogpu: less broken drawing without a Metal device. Run by anathema-bootfix (root), once per boot, before anybody can
# log in.
#
# Without a Metal device QuartzCore draws IOSurface contexts on the processor, and that path puts two or more
# transparency layers drawn in one batch in the wrong place: they vanish (text or images in opacity groups on every web
# page in Safari). An Intel Mac always has Metal, so it never takes that path. CA_DISABLE_ASYNC=1 sends each drawing
# operation alone. It costs speed, so only where Metal itself says there is no device: status 1, not a failed check.
#
# Not a full cure: a layer then gets the size of the first thing drawn into it, stretched over the whole layer. One that
# starts with its background, one image or one line of text is right; several lines of text, or an icon with a label,
# come out stretched and cut off. The real fix belongs in CoreGraphics' processor path.
#
# The variable has to be there before a login's first program starts, or Finder, the Dock and a reopened Safari miss it.
# No program can do that: launchd starts nothing in a login of its own until that login is complete, and a login takes
# over nothing from the system's environment. What launchd itself puts into a login's environment, before it starts
# anything there, is the paths of the sockets its jobs ask for (SecureSocketWithKey; ssh-agent's SSH_AUTH_SOCK comes that
# way). It joins name, "=" and path, so a name that holds "=1 " gives the value "1 =/var/run/...", which QuartzCore reads as
# the number 1. The job is only there for its two names: nothing connects to the sockets, so it never runs.
#
# An app's own XPC services (com.apple.WebKit.GPU draws Safari's pages) get nothing of a login's environment; libxpc hands
# them the app's variables that start with __XPC_, without that prefix.
PATH=/usr/bin:/bin:/usr/sbin:/sbin
A=/System/Library/LaunchAgents/com.anathema.nogpu.plist
# the last boot's answer does not count: there may be a graphics card now
rm -f $A
/usr/local/sbin/anathema-metalcheck
[ $? = 1 ] || exit 0
umask 022
cat > $A.new <<'EOF' && mv $A.new $A && echo "anathema-nogpu: no Metal device, CA_DISABLE_ASYNC=1 for logins" > /dev/console
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>com.anathema.nogpu</string>
	<key>ProgramArguments</key>
	<array>
		<string>/usr/bin/true</string>
	</array>
	<key>LimitLoadToSessionType</key>
	<string>Aqua</string>
	<key>Sockets</key>
	<dict>
		<key>app</key>
		<dict>
			<key>SecureSocketWithKey</key>
			<string>CA_DISABLE_ASYNC=1 </string>
		</dict>
		<key>xpc</key>
		<dict>
			<key>SecureSocketWithKey</key>
			<string>__XPC_CA_DISABLE_ASYNC=1 </string>
		</dict>
	</dict>
</dict>
</plist>
EOF

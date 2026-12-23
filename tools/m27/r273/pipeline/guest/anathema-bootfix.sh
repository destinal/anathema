#!/bin/sh
# anathema-bootfix: run by com.anathema.bootfix (root) at boot and when loginwindow's preferences change.
PATH=/usr/bin:/bin:/usr/sbin:/sbin
say() { echo "anathema-bootfix: $*" > /dev/console; }

# 1. Test builds with autologin only: never come up locked. loginwindow notes a locked screen in this key and locks
#    the auto-login session of every later boot ("loginUserIsAutoLoginUser ... screenWasLocked"). A machine without an
#    auto-login user (every shipped build) is left alone: its lock screen and login window stay as Apple has them.
P=/Library/Preferences/com.apple.loginwindow
defaults read $P autoLoginUser >/dev/null 2>&1 &&
[ "$(defaults read $P autoLoginUserScreenLocked 2>/dev/null)" = 1 ] && {
	defaults write $P autoLoginUserScreenLocked -bool false; say "cleared autoLoginUserScreenLocked"; }

# the rest once per boot
[ -e /var/run/anathema-bootfix.done ] && exit 0

# 2. No display, disk or system sleep by itself: the idle lock starts from them. Asked for (pmset sleepnow, the menu)
#    system sleep works where the drivers do. The kernel refuses it until it is told that the system has booted, which
#    loginwindow does; a headless machine has none.
pmset -a displaysleep 0 disksleep 0 sleep 0 >/dev/null 2>&1
launchctl print system/com.apple.loginwindow >/dev/null 2>&1 || pmset boot >/dev/null 2>&1

# 3. dyld looks for the x86_64 shared cache where a real 27 keeps it and prints "open() failed due to 2" at every
#    program start before it falls back to /System/Library/dyld.
L=/System/Cryptexes/Rosetta/System/Library
[ -e $L/dyld ] || { mkdir -p $L && ln -s /System/Library/dyld $L/dyld && say "linked $L/dyld"; }

n=0; until diskutil list >/dev/null 2>&1 || [ $n -ge 60 ]; do n=$((n+1)); sleep 1; done

# 4. The kernel makes low-priority threads sleep before each disk read while others read. It leaves that out for drives
#    that schedule by priority themselves, which is every Apple SSD and no PC's drive (DK_FEATURE_PRIORITY in xnu's
#    vfs_init_io_attributes), so parts of an app's first start wait here as on no Mac. Only when / is on an SSD: on a
#    hard disk the sleeping helps.
diskutil info / 2>/dev/null | grep -q "Solid State: *Yes" &&
	sysctl debug.lowpri_throttle_enabled=0 >/dev/null 2>&1 && say "startup drive is an SSD: disk throttling off"

# 5. The Data volume, if the boot task did not mount it (see anathema-datavol).
/usr/local/sbin/anathema-datavol
: > /var/run/anathema-bootfix.done

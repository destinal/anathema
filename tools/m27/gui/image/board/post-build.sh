#!/bin/sh
# Buildroot post-build: nothing but removing what an installer never uses. Firmware and our own programs are
# added by ../build.sh, which knows the kernel modules that were built.
set -eu
T=$1
rm -rf "$T/usr/share/man" "$T/usr/share/doc" "$T/usr/share/info" "$T/usr/share/bash-completion"
rm -rf "$T/etc/init.d" "$T/etc/network" "$T/etc/profile.d"
# linux-firmware installs nothing by itself here (no board option is on), but keep that true
rm -rf "$T/lib/firmware/.git"

#!/bin/sh
# no-ready-files.sh FOLDER...: fails when a folder holds a part of a TEST image that uses ready files (anathema-core
# built with --features ready-files, or the marker file). Everything that packs a release runs it.
[ $# -gt 0 ] || { echo "usage: no-ready-files.sh FOLDER..." >&2; exit 2; }
for d in "$@"; do
	[ -d "$d" ] || { echo "no-ready-files.sh: $d is not a folder" >&2; exit 2; }
done
bad=$(find "$@" -path '*/etc/anathema/ready-files' -print; grep -rlaF "ANATHEMA-TEST ready files" "$@")
[ -z "$bad" ] || { echo "a TEST build that uses ready files must not be in a release:" >&2; echo "$bad" >&2; exit 1; }

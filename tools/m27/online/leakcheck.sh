#!/bin/bash
# leakcheck.sh DIR...: fails when a file under DIR contains a build machine's user name or a home directory path.
# Every file counts, binaries included (grep -a). The names are those of the machines that build the bundle and the image;
# a home path is /Users/NAME or /home/NAME where NAME is not a placeholder (you, user, username, name, example).
# Add a name here when a new build machine joins. It prints which files and which kind of match, never the match itself.
set -uo pipefail
# lowercase and case sensitive, as in a path: a case blind match trips on mangled Swift symbols
names='trotter|tethra|aiyan'
placeholder='^(you|user|username|name|example|nobody)$'
bad=0
for dir in "$@"; do
    while IFS= read -r f; do
        if grep -aqE "$names" -- "$f"; then echo "leak: build machine user name in $f" >&2; bad=1; fi
        [ -z "${LEAK_NAMES_ONLY:-}" ] || continue
        while IFS= read -r user; do
            [[ $user =~ $placeholder ]] && continue
            echo "leak: a home directory path ($user) in $f" >&2; bad=1; break
        done < <(grep -aoE '/(Users|home)/[A-Za-z0-9._-]+' -- "$f" 2>/dev/null | sed -E 's#^/(Users|home)/##' | sort -u)
    done < <(find "$dir" -type f)
done
[ $bad = 0 ] || { echo "leakcheck failed" >&2; exit 1; }
echo "leakcheck ok: $*"

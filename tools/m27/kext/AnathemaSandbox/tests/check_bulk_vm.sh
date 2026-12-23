#!/bin/bash
# In the VM, as root, with cb (check_bulk_vm.c) in this folder: the same run on genuine 27.3 and on ours, to compare.
cd "$(dirname "$0")"; chmod 755 cb; cp cb /Users/Shared/cb.new; mv -f /Users/Shared/cb.new /Users/Shared/cb.bin; B=/Users/Shared/cb.bin; u=$(stat -f %Su /dev/console)
D=/Users/Shared/cbt; mkdir -p $D/no $D/yes; for f in $D/a $D/no/n $D/yes/y; do echo x > $f; done; echo x > $D/r600; chmod 600 $D/r600; chown -R $u $D/a $D/yes; chmod -R a+rX $D/no
echo "== self as $u"; sudo -u $u $B self $D/a; echo "== self as root"; $B self $D/a | head -1
F="$D/a $D/no/n $D/yes/y $D/r600"
sudo -u $u sandbox-exec -p "(version 1)(allow default)(deny file-read* (subpath \"/private$D/no\") (subpath \"$D/no\"))" /bin/sleep 600 & sleep 2; S=$(pgrep -f "^/bin/sleep 600")
sudo -u $u sandbox-exec -p "(version 1)(allow default)(deny file-read* (subpath \"$D\"))(allow file-read* (subpath \"$D/yes\"))" /bin/sleep 601 & sleep 2; T=$(pgrep -f "^/bin/sleep 601")
[ -n "$S" ] && [ "$S" != "$T" ] || echo "SANDBOXED TARGETS NOT UP: $S $T"
CB_UID=1 $B check 1 file-read-data $D/a | sed "s/^/with the unique id: /"
echo "== files: a no/n yes/y r600(root only)"
for op in file-read-data file-read-metadata file-read\* file-write-data forbidden-exec; do
 echo "-- $op"; echo -n "deny no/:      "; $B check $S "$op" $F; echo -n "allow yes/:    "; $B check $T "$op" $F; echo -n "launchd:       "; $B check 1 "$op" $F
 M=$(pgrep -x mds); echo -n "mds:           "; $B check $M "$op" $F; done
echo -n "bob or nobody asks about root's mds: "; sudo -u nobody $B check $(pgrep -x mds) file-read-data $D/a
echo -n "from inside a sandbox (deny no/):    "; cd /; sandbox-exec -p "(version 1)(allow default)(deny file-read-data (subpath \"$D/no\"))" $B check 1 file-read-data $F
kill $S $T; for i in 1 2 3; do CB_TIME=1 $B check 1 file-read-data $F; done

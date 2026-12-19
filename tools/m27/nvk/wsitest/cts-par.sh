# in the guest: cts-par.sh LIST OUT JOBS LIMIT   the cases of LIST dealt out to JOBS copies of cts-guest.sh at the same time
L=$1 O=$2 J=$3; mkdir -p "$O"; i=0; while [ $i -lt $J ]; do mkdir -p "$O/$i"; awk -v j=$J -v i=$i 'NR%j==i' "$L" > "$O/$i.list"; sh ./cts-guest.sh "$O/$i.list" "$O/$i" $4 > "$O/$i.say" 2>&1 & i=$((i+1)); done; wait
cat "$O"/[0-9]*/result.txt > "$O/result.txt"; echo "$(wc -l < "$O/result.txt") of $(wc -l < "$L") cases"; cut -f2 "$O/result.txt" | sort | uniq -c

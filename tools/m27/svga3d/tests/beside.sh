# beside.sh, in the VM: three programs at once that work, while others beside them lose their device
B=/System/Library/Extensions/AnathemaMetal-5116a3d05116a3d0.bundle; export DRV=$B/Contents/Resources/Vulkan/lib/libvulkan_svga3d.dylib
cd /tmp/m
sudo -n md5 -q $DRV
work() { for i in $(seq $3); do sudo -n ANATHEMA_METAL_NO_PIPELINE_CACHE=1 perl -e 'alarm 100; exec @ARGV' ./r2test $2 > /tmp/w$1.$i 2>&1; echo $? >> /tmp/w$1.$i; done; }
P=(); work 1 tex 4 & P+=$!; work 2 wind 4 & P+=$!; work 3 path 4 & P+=$!
for n in 1 2 5 9 10 11 12 14 15 16 17 18 20 25 30 40; do sudo -n env ANASVGA_SPOIL=$n ANATHEMA_METAL_NO_PIPELINE_CACHE=1 perl -e 'alarm 60; exec @ARGV' ./r2test tex > /tmp/s$n 2>&1; r=$?; echo "spoiled at $n: rc $r, $(grep -c ^PASS /tmp/s$n) right $(grep -c ^FAIL /tmp/s$n) wrong; $(grep -m1 -i 'refused\|lost' /tmp/s$n | cut -c1-120)"; done
wait $P
for w in 1 2 3; do for i in 1 2 3 4; do echo "worker $w round $i: rc $(tail -1 /tmp/w$w.$i) right $(grep -c ^PASS /tmp/w$w.$i) wrong $(grep -c ^FAIL /tmp/w$w.$i)"; done; done | sort | uniq
sudo -n dmesg | grep "svga3d: " | tail -7 | cut -c1-160

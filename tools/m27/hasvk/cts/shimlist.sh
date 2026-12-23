#!/bin/bash
# shimlist.sh LIST, on the Dell in ~/haswell/vk/cts/full: LIST.txt on hasvk over Mesa's noop drm shim (no chip), 6 at once; LIST-can.txt = what the driver supports, LIST-abort.txt = where it aborts
cd ~/haswell/vk/cts/full; L=$1; export INTEL_STUB_GPU_PLATFORM=hsw INTEL_STUB_GPU_DEVICE_ID=0x0412 hasvk_report_vk_1_3_version=true VKSHIM_DRIVER=$HOME/haswell/vk/shim/src/intel/vulkan_hasvk/libvulkan_intel_hasvk.so LD_LIBRARY_PATH=$HOME/haswell/clc/usr/lib VKLIB=$HOME/haswell/vk/cts/vkshim.so PREVAR=LD_PRELOAD PRE=$HOME/haswell/vk/shim/src/intel/tools/libintel_noop_drm_shim.so MAXCRASH=2000 T=60
mkdir -p shim-$L; split -n r/6 $L.txt shim-$L/p; for p in shim-$L/p??; do nice -n 19 ./runlist.sh $p.d $p 100 > $p.log 2>&1 & done; wait
cat shim-$L/p??.d/result.txt | sort > $L-shim.txt; cat shim-$L/p??.log | grep -a "rc 134\|rc 139\|rc 124" > $L-abort.txt
python3 -I - $L <<'P'
import sys; L=sys.argv[1]; r={l.split('\t')[0]:l.split('\t')[1] for l in open(L+'-shim.txt')}
open(L+'-can.txt','w').write(''.join(c for c in open(L+'.txt') if r.get(c.strip()) not in ('NotSupported','none')))
P
cut -f2 $L-shim.txt | sort | uniq -c; wc -l $L-can.txt $L-abort.txt; grep -ah "Assertion" shim-$L/p??.d/*.err | sed 's/.*\(mesa.src.*\)/\1/' | sort | uniq -c | sort -rn | head -20 | cut -c1-220

# Crash census

`census_vm.py` boots a disk, logs in, runs `guest/walk.sh` (eleven apps, one after the other) and copies the reports out;
`census.py OUT` groups the crashes. Exit 3 and `VOID` mean that the run says nothing, not that there were no crashes.

The VM keeps `virtio-rng-pci` although Apple's driver spins one core on it: earlier censuses had it, and only runs with the same hardware compare.

#!/bin/bash
# Hardware coverage report for the live image. Run inside the booted installer (rescue shell or ssh-less serial).
# Prints what is loaded, which drivers exist for each class, and which firmware files their modules declare that the image lacks.
K=$(uname -r); M=/lib/modules/$K
echo "== kernel $K, $(lsmod | wc -l) modules loaded"
echo "== block/input/net now: $(ls /sys/block | tr '\n' ' ') | $(ls /sys/class/net | tr '\n' ' ')"
echo "== loaded: $(lsmod | awk 'NR>1{print $1}' | grep -E '^(nvme|ahci|vmd|xhci_pci|ehci_pci|usb_storage|uas|sdhci_pci|rtsx_pci_sdmmc|e1000e|igb|igc|r8169|tg3|atkbd|i8042|usbhid|hid_generic|hid_multitouch|i2c_hid_acpi|intel_lpss_pci|e1000|virtio_net|rtl8139|8139cp)$' | tr '\n' ' ')"
want="vmd nvme ahci uas usb_storage sdhci_pci rtsx_pci_sdmmc rtsx_usb_sdmmc xhci_pci ehci_pci r8169 e1000e igb igc atlantic tg3 bnx2 bnx2x r8152 ax88179_178a cdc_ether cdc_ncm rndis_host ipheth iwlwifi iwlmvm rtw88_pci rtw89_pci mt7921e mt7925e ath10k_pci ath11k_pci ath12k brcmfmac i2c_hid_acpi hid_multitouch intel_lpss_pci i2c_designware_pci thunderbolt typec_ucsi cfg80211"
for m in $want; do
    f=$(modinfo -n "$m" 2>/dev/null) || f=
    if [ -n "$f" ] || grep -q "^kernel/.*/$m\.ko" $M/modules.builtin 2>/dev/null; then echo "present $m"; else echo "MISSING $m"; fi
done
echo "== regulatory.db: $(ls /lib/firmware/regulatory.db* 2>/dev/null | tr '\n' ' ')"
echo "== firmware declared by network, wifi, storage modules but absent (exact names only)"
find $M/kernel/drivers/net $M/kernel/drivers/nvme $M/kernel/drivers/scsi $M/kernel/drivers/mmc -name '*.ko*' 2>/dev/null | while read -r ko; do
    for fw in $(modinfo -F firmware "$ko" 2>/dev/null); do
        case $fw in *'*'*|*'%'*) continue ;; esac
        [ -e "/lib/firmware/$fw" ] || [ -e "/lib/firmware/$fw.zst" ] || [ -e "/lib/firmware/$fw.xz" ] || echo "$(basename "$ko" | sed 's/\.ko.*//') $fw"
    done
done | sort -u > /tmp/missingfw
echo "absent: $(wc -l < /tmp/missingfw) files, by driver:"; awk '{c[$1]++} END{for(d in c) print c[d], d}' /tmp/missingfw | sort -rn | head -25

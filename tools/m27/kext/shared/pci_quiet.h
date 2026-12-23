// SPDX-License-Identifier: MIT
// The last step of a PCI driver's stop(), after the chip was told to stop and its interrupt source is gone, and before
// the memory it could write to is given back: the card loses the right to start transfers of its own. "Stop" on the chip
// is a request, and a start() that failed half way never made it; a card that goes on writing writes into memory that
// belongs to somebody else by then. Called from stop() while the device is still open; docs/kext-citizenship.md.
#pragma once
#include <IOKit/pci/IOPCIDevice.h>

static inline void anaPCIQuiet(IOPCIDevice *pci)
{
	if (!pci) return;
	pci->setBusMasterEnable(false);
	(void)pci->configRead16(kIOPCIConfigCommand);      // the write has reached the card once this is answered
}

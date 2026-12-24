/*	$OpenBSD: pchgpio.c,v 1.19 2025/08/21 03:12:11 jsg Exp $	*/
/*
 * Copyright (c) 2020 Mark Kettenis
 * Copyright (c) 2020 James Hastings
 *
 * Permission to use, copy, modify, and distribute this software for any
 * purpose with or without fee is hereby granted, provided that the above
 * copyright notice and this permission notice appear in all copies.
 *
 * THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
 * WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
 * MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
 * ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
 * WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
 * ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
 * OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.
 */
/*
 * AnathemaIntelGPIO: OpenBSD's pchgpio(4) for macOS 27 (IOKit). The GPIO
 * controller of Intel's PCHs since Skylake (ids: pchgpio.h); the interrupt of
 * a laptop's I2C HID touchpad is a GpioInt on it.
 *
 * It is an IOInterruptController, used just as AnathemaAMDGPIO is: a client
 * puts the controller's InterruptControllerName (a property of this service)
 * into its own IOInterruptControllers and { pin, GpioInt interrupt flags }
 * (two 32-bit words) into its IOInterruptSpecifiers. AnathemaI2CHID does so,
 * and polls when this refuses the pin.
 *
 * Differences from OpenBSD beyond those in pchgpio.h, and why:
 * - The registers are checked against the tables before anything else
 *   (pchgpio_layout_ok); start writes nothing and takes no interrupt. That
 *   happens when the first client asks for a pin: desktops have this
 *   controller too, without a client.
 * - Only a pin somebody registered is ever configured, and only if the
 *   firmware left it to the host (pchgpio_pad_check). When the client goes,
 *   the pad gets its old configuration back.
 * - IOKit masks a level interrupt while its handler's work loop runs (the
 *   I2C read cannot happen at interrupt level) and unmasks it after. The
 *   status bit is latched again meanwhile, because the line is still on: it
 *   is cleared before the unmasking, or every report would bring a second
 *   interrupt with nothing to read. An edge that comes meanwhile is kept.
 * - After a sleep only registered pins are put back, with the mask as it is
 *   now and not as it was; OpenBSD also restores pads of others that lost
 *   their configuration, which are the firmware's business here.
 * - Read and write of pins (acpi_gpio read_pin, write_pin) are not ported.
 */
#include <IOKit/IOService.h>
#include <IOKit/IOInterruptController.h>
#include <IOKit/IOInterrupts.h>
#include <IOKit/IOLib.h>
#include <IOKit/IOLocks.h>
#include <IOKit/IOPlatformExpert.h>
#include <IOKit/IOMemoryDescriptor.h>
#include <IOKit/acpi/IOACPIPlatformDevice.h>
#include "pchgpio.h"

struct pchgpio_pincfg {
	uint32_t	flags;		/* GpioInt flags of the handler */
	uint32_t	found_dw0;	/* before this driver took the pad */
	uint32_t	pad_cfg_dw0;	/* saved over a sleep */
	uint32_t	pad_cfg_dw1;
	uint32_t	count;		/* interrupts so far */
	const char	*refused;	/* why a client didn't get the pin */
};

class AnathemaIntelGPIO : public IOInterruptController {
	OSDeclareDefaultStructors(AnathemaIntelGPIO)

	IOMemoryMap *sc_map[PCHGPIO_MAXCOM];
	volatile uint8_t *sc_base[PCHGPIO_MAXCOM];
	const struct pchgpio_device *sc_device;
	struct pchgpio_regs sc_regs;
	IOSimpleLock *sc_lock;		/* read-modify-write of registers */
	const OSSymbol *sc_name;
	int sc_npins;
	bool sc_asleep;
	bool sc_established;		/* the controller's own interrupt is taken */
	uint32_t sc_count;		/* interrupts so far */
	struct pchgpio_storm sc_storm;
	struct pchgpio_pincfg *sc_pin_cfg;

	static uint32_t
	read4_cb(void *c, int bar, uint32_t off)
	{
		return *(volatile uint32_t *)
		    (((AnathemaIntelGPIO *)c)->sc_base[bar] + off);
	}
	static void
	write4_cb(void *c, int bar, uint32_t off, uint32_t v)
	{
		*(volatile uint32_t *)
		    (((AnathemaIntelGPIO *)c)->sc_base[bar] + off) = v;
	}
	uint32_t
	read4(int bar, uint32_t off)
	{
		return pchgpio_read(&sc_regs, bar, off);
	}
	void
	write4(int bar, uint32_t off, uint32_t v)
	{
		pchgpio_write(&sc_regs, bar, off, v);
	}

	/* reg = (reg & ~clear) | set, safe against the interrupt routine */
	void
	update4(int bar, uint32_t off, uint32_t clear, uint32_t set)
	{
		IOInterruptState s = IOSimpleLockLockDisableInterrupt(sc_lock);
		write4(bar, off, (read4(bar, off) & ~clear) | set);
		IOSimpleLockUnlockEnableInterrupt(sc_lock, s);
	}

	/* the pin and flags a client asks for, -1 if it is no pin of ours */
	int
	specifier(IOService *nub, int source, uint32_t *flags,
	    struct pchgpio_pin *p)
	{
		OSArray *specs = OSDynamicCast(OSArray,
		    nub->getProperty(gIOInterruptSpecifiersKey));
		OSData *d = specs ?
		    OSDynamicCast(OSData, specs->getObject(source)) : nullptr;
		if (!d || d->getLength() < 4)
			return -1;
		const uint32_t *w = (const uint32_t *)d->getBytesNoCopy();
		int pin = (int)w[0];
		*flags = d->getLength() >= 8 ? w[1] : LR_GPIO_LEVEL;
		if (pin < 0 || pin >= sc_npins ||
		    !pchgpio_find_pin(sc_device, pin, p))
			return -1;
		return pin;
	}

	void pchgpio_pin_intr(int pin, const struct pchgpio_pin *p);
	static void
	pin_intr_cb(void *arg, int pin, const struct pchgpio_pin *p)
	{
		((AnathemaIntelGPIO *)arg)->pchgpio_pin_intr(pin, p);
	}

	bool refuse(IOService *provider, const char *why);
	void pchgpio_save();
	void pchgpio_restore();
	void report();

public:
	bool start(IOService *provider) override;
	void free() override;
	IOReturn setPowerState(unsigned long state, IOService *) override;
	bool
	serializeProperties(OSSerialize *s) const override
	{
		const_cast<AnathemaIntelGPIO *>(this)->report();
		return IOInterruptController::serializeProperties(s);
	}

	IOReturn registerInterrupt(IOService *nub, int source, void *target,
	    IOInterruptHandler handler, void *refCon) override;
	IOReturn unregisterInterrupt(IOService *nub, int source) override;
	IOReturn getInterruptType(IOService *nub, int source,
	    int *interruptType) override;
	IOInterruptAction getInterruptHandlerAddress(void) override;
	IOReturn handleInterrupt(void *refCon, IOService *nub,
	    int source) override;
	bool
	vectorCanBeShared(IOInterruptVectorNumber, IOInterruptVector *) override
	{
		return false;
	}
	/* the pad is set up in registerInterrupt, where it can be refused */
	void
	initVector(IOInterruptVectorNumber, IOInterruptVector *) override
	{
	}
	int getVectorType(IOInterruptVectorNumber, IOInterruptVector *) override;
	void disableVectorHard(IOInterruptVectorNumber,
	    IOInterruptVector *) override;
	void enableVector(IOInterruptVectorNumber, IOInterruptVector *) override;
};

OSDefineMetaClassAndStructors(AnathemaIntelGPIO, IOInterruptController)

/* a driver that didn't start has no state to show, so the ACPI node says why */
bool
AnathemaIntelGPIO::refuse(IOService *provider, const char *why)
{
	IOLog("AnathemaIntelGPIO: %s: %s, left alone\n", provider->getName(),
	    why);
	provider->setProperty("AnathemaIntelGPIO state", why);
	return false;
}

bool
AnathemaIntelGPIO::start(IOService *provider)
{
	IOACPIPlatformDevice *acpi =
	    OSDynamicCast(IOACPIPlatformDevice, provider);
	const char *hid = nullptr;
	char name[48];

	if (!acpi || !IOService::start(provider))
		return false;

	for (int i = 0; i < PCHGPIO_NDEVICES && !hid; i++) {
		OSString *s = OSString::withCString(pchgpio_devices[i].hid);
		if (s && provider->compareName(s))
			hid = pchgpio_devices[i].hid;
		OSSafeReleaseNULL(s);
	}
	sc_device = pchgpio_lookup(hid);
	if (!sc_device)
		return false;

	for (int i = 0; i < pchgpio_nbars(sc_device); i++) {
		sc_map[i] = provider->mapDeviceMemoryWithIndex(i,
		    kIOMapInhibitCache);
		if (!sc_map[i] || sc_map[i]->getLength() < 0x1000)
			return refuse(provider, "can't map its registers");
		sc_base[i] = (volatile uint8_t *)sc_map[i]->getVirtualAddress();
	}
	sc_regs = { read4_cb, write4_cb, this };
	if (!pchgpio_layout_ok(&sc_regs, sc_device))
		return refuse(provider, "other registers than its id says");

	sc_npins = sc_device->npins;
	sc_lock = IOSimpleLockAlloc();
	sc_pin_cfg = IONew(struct pchgpio_pincfg, sc_npins);
	vectors = IONew(IOInterruptVector, sc_npins);
	if (sc_pin_cfg)
		bzero(sc_pin_cfg, sc_npins * sizeof(*sc_pin_cfg));
	if (vectors)
		bzero(vectors, sc_npins * sizeof(IOInterruptVector));
	if (!sc_lock || !sc_pin_cfg || !vectors)
		return false;
	for (int i = 0; i < sc_npins; i++)
		if (!(vectors[i].interruptLock = IOLockAlloc()))
			return false;

	/* one name per controller: a machine may have more than one */
	snprintf(name, sizeof(name), "AnathemaIntelGPIO@%llx",
	    provider->getRegistryEntryID());
	sc_name = OSSymbol::withCString(name);
	if (!sc_name)
		return false;

	if (getPlatform()->registerInterruptController(
	    const_cast<OSSymbol *>(sc_name), this) != kIOReturnSuccess)
		return false;
	setProperty("InterruptControllerName", const_cast<OSSymbol *>(sc_name));

	static IOPMPowerState states[2] = {
		{kIOPMPowerStateVersion1, 0, 0, 0},
		{kIOPMPowerStateVersion1, kIOPMDeviceUsable, kIOPMPowerOn,
		    kIOPMPowerOn},
	};
	PMinit();
	provider->joinPMtree(this);
	registerPowerDriver(this, states, 2);
	makeUsable();

	IOLog("AnathemaIntelGPIO: %s %s addr 0x%llx, %d communities, %d pins\n",
	    provider->getName(), hid,
	    (unsigned long long)sc_map[0]->getPhysicalAddress(),
	    pchgpio_nbars(sc_device), sc_npins);
	registerService();
	return true;
}

/* also after a start that failed half way */
void
AnathemaIntelGPIO::free()
{
	for (int i = 0; vectors && i < sc_npins; i++)
		if (vectors[i].interruptLock)
			IOLockFree(vectors[i].interruptLock);
	if (vectors)
		IODelete(vectors, IOInterruptVector, sc_npins);
	vectors = nullptr;
	if (sc_pin_cfg)
		IODelete(sc_pin_cfg, struct pchgpio_pincfg, sc_npins);
	if (sc_lock)
		IOSimpleLockFree(sc_lock);
	for (int i = 0; i < PCHGPIO_MAXCOM; i++)
		OSSafeReleaseNULL(sc_map[i]);
	OSSafeReleaseNULL(sc_name);
	IOInterruptController::free();
}

/* pchgpio_activate: DVACT_SUSPEND and DVACT_RESUME */
IOReturn
AnathemaIntelGPIO::setPowerState(unsigned long state, IOService *)
{
	if (!state && !sc_asleep) {
		pchgpio_save();
		sc_asleep = true;
	} else if (state && sc_asleep) {
		pchgpio_restore();
		sc_asleep = false;
	}
	return IOPMAckImplied;
}

void
AnathemaIntelGPIO::pchgpio_save()
{
	struct pchgpio_pin p;

	for (int pin = 0; pin < sc_npins; pin++) {
		if (!vectors[pin].interruptRegistered ||
		    !pchgpio_find_pin(sc_device, pin, &p))
			continue;
		sc_pin_cfg[pin].pad_cfg_dw0 = read4(p.bar, p.dw0);
		sc_pin_cfg[pin].pad_cfg_dw1 = read4(p.bar, p.dw0 + 4);
	}
}

/*
 * The BIOS on Lenovo Thinkpads based on Intel's Tiger Lake platform have a
 * bug where the GPIO pin that is used for the touchpad interrupt gets reset
 * when entering S3 and isn't properly restored upon resume. So every
 * registered pin is written again, its ownership too: it was the host's when
 * it was registered.
 */
void
AnathemaIntelGPIO::pchgpio_restore()
{
	struct pchgpio_pin p;

	for (int pin = 0; pin < sc_npins; pin++) {
		IOInterruptVector *vector = &vectors[pin];

		if (!vector->interruptRegistered ||
		    !pchgpio_find_pin(sc_device, pin, &p))
			continue;
		if (read4(p.bar, p.own) >> p.own_shift & 3) {
			sc_pin_cfg[pin].refused = "not the host's pad since a sleep";
			continue;
		}
		if (read4(p.bar, p.dw0) != sc_pin_cfg[pin].pad_cfg_dw0)
			IOLog("AnathemaIntelGPIO: pin %d lost its "
			    "configuration in the sleep: 0x%08x, was 0x%08x\n",
			    pin, (unsigned)read4(p.bar, p.dw0),
			    (unsigned)sc_pin_cfg[pin].pad_cfg_dw0);
		update4(p.bar, p.ie, p.bit, 0);
		write4(p.bar, p.dw0, sc_pin_cfg[pin].pad_cfg_dw0);
		write4(p.bar, p.dw0 + 4, sc_pin_cfg[pin].pad_cfg_dw1);
		update4(p.bar, p.host, 0, p.bit);
		write4(p.bar, p.is, p.bit);
		if (!vector->interruptDisabledHard)
			update4(p.bar, p.ie, 0, p.bit);
	}
}

IOReturn
AnathemaIntelGPIO::registerInterrupt(IOService *nub, int source, void *target,
    IOInterruptHandler handler, void *refCon)
{
	struct pchgpio_pin p;
	uint32_t flags, conf;
	int pin = specifier(nub, source, &flags, &p);
	const char *why;
	IOReturn r;

	if (pin < 0)
		return kIOReturnBadArgument;
	if (vectors[pin].interruptRegistered)
		return kIOReturnNoResources;

	why = pchgpio_pad_check(&sc_regs, &p);
	if (!why) {
		/* its own interrupt off while the trigger changes */
		sc_pin_cfg[pin].found_dw0 = read4(p.bar, p.dw0);
		conf = pchgpio_intr_conf(sc_pin_cfg[pin].found_dw0, flags);
		update4(p.bar, p.ie, p.bit, 0);
		write4(p.bar, p.dw0, conf);
		if ((read4(p.bar, p.dw0) ^ conf) & PCHGPIO_CONF_INTR)
			why = "locked by the firmware";
	}
	sc_pin_cfg[pin].refused = why;
	if (why) {
		IOLog("AnathemaIntelGPIO: pin %d for %s refused: %s\n", pin,
		    nub->getName(), why);
		return kIOReturnNotPermitted;
	}

	if (!sc_established) {
		r = getProvider()->registerInterrupt(0, this,
		    getInterruptHandlerAddress(), nullptr);
		if (r != kIOReturnSuccess) {
			IOLog("AnathemaIntelGPIO: %s: can't establish "
			    "interrupt: 0x%x\n", getProvider()->getName(), r);
			write4(p.bar, p.dw0, sc_pin_cfg[pin].found_dw0);
			sc_pin_cfg[pin].refused = "the controller has no interrupt";
			return r;
		}
		sc_established = true;
		getProvider()->enableInterrupt(0);
	}
	sc_pin_cfg[pin].flags = flags;
	r = IOInterruptController::registerInterrupt(nub, source, target,
	    handler, refCon);
	if (r != kIOReturnSuccess)
		write4(p.bar, p.dw0, sc_pin_cfg[pin].found_dw0);
	IOLog("AnathemaIntelGPIO: pin %d (%s, %s) for %s: 0x%x\n", pin,
	    pchgpio_is_edge(flags) ? "edge" : "level",
	    (flags & LR_GPIO_POLARITY) == LR_GPIO_ACTLO ? "active low" :
	    (flags & LR_GPIO_POLARITY) == LR_GPIO_ACTBOTH ? "both" :
	    "active high", nub->getName(), r);
	return r;
}

IOReturn
AnathemaIntelGPIO::unregisterInterrupt(IOService *nub, int source)
{
	struct pchgpio_pin p;
	uint32_t flags;
	int pin = specifier(nub, source, &flags, &p);
	bool had = pin >= 0 && vectors[pin].interruptRegistered;
	IOReturn r = IOInterruptController::unregisterInterrupt(nub, source);

	if (had && !vectors[pin].interruptRegistered) {
		update4(p.bar, p.ie, p.bit, 0);
		write4(p.bar, p.dw0, sc_pin_cfg[pin].found_dw0);
	}
	return r;
}

/* asked before the handler is registered, so from the specifier itself */
IOReturn
AnathemaIntelGPIO::getInterruptType(IOService *nub, int source,
    int *interruptType)
{
	struct pchgpio_pin p;
	uint32_t flags;

	if (!interruptType || specifier(nub, source, &flags, &p) < 0)
		return kIOReturnBadArgument;
	*interruptType = pchgpio_is_edge(flags) ? kIOInterruptTypeEdge :
	    kIOInterruptTypeLevel;
	return kIOReturnSuccess;
}

int
AnathemaIntelGPIO::getVectorType(IOInterruptVectorNumber pin,
    IOInterruptVector *)
{
	return pchgpio_is_edge(sc_pin_cfg[pin].flags) ? kIOInterruptTypeEdge :
	    kIOInterruptTypeLevel;
}

/* pchgpio_intr_enable */
void
AnathemaIntelGPIO::enableVector(IOInterruptVectorNumber pin,
    IOInterruptVector *)
{
	struct pchgpio_pin p;

	if (!pchgpio_find_pin(sc_device, (int)pin, &p))
		return;
	/* latched while the client was still reading: see the top */
	if (!pchgpio_is_edge(sc_pin_cfg[pin].flags))
		write4(p.bar, p.is, p.bit);
	update4(p.bar, p.ie, 0, p.bit);
}

/* pchgpio_intr_disable; the status bit still latches */
void
AnathemaIntelGPIO::disableVectorHard(IOInterruptVectorNumber pin,
    IOInterruptVector *)
{
	struct pchgpio_pin p;

	if (pchgpio_find_pin(sc_device, (int)pin, &p))
		update4(p.bar, p.ie, p.bit, 0);
}

/* pchgpio_intr_handle */
void
AnathemaIntelGPIO::pchgpio_pin_intr(int pin, const struct pchgpio_pin *p)
{
	IOInterruptVector *vector = &vectors[pin];

	sc_pin_cfg[pin].count++;
	if (!vector->interruptRegistered) {
		/* Mask unhandled interrupt: it would hold the line for ever */
		update4(p->bar, p->ie, p->bit, 0);
		return;
	}
	vector->interruptActive = 1;
	if (!vector->interruptDisabledSoft) {
		write4(p->bar, p->is, p->bit);
		vector->handler(vector->target, vector->refCon, vector->nub,
		    vector->source);
		/*
		 * IOInterruptEventSource disables a level interrupt until its
		 * work loop has run: it would come back at once if left
		 * unmasked.
		 */
		if (vector->interruptDisabledSoft &&
		    !pchgpio_is_edge(sc_pin_cfg[pin].flags)) {
			vector->interruptDisabledHard = 1;
			disableVectorHard(pin, vector);
		}
	} else {
		/* the status bit stays: enableVector brings an edge back */
		vector->interruptDisabledHard = 1;
		disableVectorHard(pin, vector);
	}
	vector->interruptActive = 0;
}

IOInterruptAction
AnathemaIntelGPIO::getInterruptHandlerAddress(void)
{
	return OSMemberFunctionCast(IOInterruptAction, this,
	    &AnathemaIntelGPIO::handleInterrupt);
}

/* pchgpio_intr, at interrupt level: the controller's line is shared */
IOReturn
AnathemaIntelGPIO::handleInterrupt(void *, IOService *, int)
{
	uint64_t t, ns;
	int found;

	sc_count++;
	found = pchgpio_intr(&sc_regs, sc_device, pin_intr_cb, this);
	clock_get_uptime(&t);
	absolutetime_to_nanoseconds(t, &ns);
	if (pchgpio_storm(&sc_storm, found, ns / 1000000000))
		getProvider()->disableInterrupt(0);
	return kIOReturnSuccess;
}

/* "AnathemaIntelGPIO state": what a report needs when a touchpad stays dead */
void
AnathemaIntelGPIO::report()
{
	struct pchgpio_pin p;
	char s[400];
	size_t n;

	n = snprintf(s, sizeof(s), "%s, %u interrupts%s",
	    sc_established ? "in use" : "no client, left alone",
	    (unsigned)sc_count, sc_storm.over ? ", line given up (storm)" : "");
	for (int pin = 0; vectors && sc_pin_cfg && pin < sc_npins &&
	    n < sizeof(s) - 130; pin++) {
		const struct pchgpio_pincfg *c = &sc_pin_cfg[pin];

		if ((!vectors[pin].interruptRegistered && !c->count &&
		    !c->refused) || !pchgpio_find_pin(sc_device, pin, &p))
			continue;
		n += snprintf(s + n, sizeof(s) - n,
		    "; pin %d%s%s: %u interrupts, register 0x%08x", pin,
		    c->refused ? " refused, " : vectors[pin].interruptRegistered
		    ? "" : " (no client)", c->refused ? c->refused : "",
		    (unsigned)c->count,
		    sc_asleep ? 0 : (unsigned)read4(p.bar, p.dw0));
	}
	setProperty("AnathemaIntelGPIO state", s);
}

// AnathemaMetalProbe: a device-less IOAccelerator that names a Metal plugin bundle (boot-arg anametal=1: the Metal
// layer, tools/m27/metal), or the probe bundle used to learn at run time what
// Metal.framework and IOGPU.framework ask of the kernel side (clean-room T1 task "stub device probe", U2/U3).
// Off unless the boot-arg anaprobe=N is set: 1 names AnathemaProbeDeviceA (an NSObject device), 2 names
// AnathemaProbeDeviceB (an IOGPUMetalDevice subclass), 3 names no class (does Metal fall back to the bundle's
// principal class?). Every user client open and every call on it is logged and answered with an error, and each
// distinct call shape is counted in the service's "ProbeCalls" property, so `ioreg` shows them without the log.
// Root may change MetalPluginName/MetalPluginClassName at run time through setProperties, to switch variants
// without a reboot. ProbeAnswer = "zero" (root, setProperties) makes the user clients of processes named
// ProbeAnswerProcess (default mtlprobe) answer every call with success and zero-filled outputs, and shared memory
// with a zeroed 64 KiB buffer, so the next call a client makes after each one can be seen; "error" (the default)
// refuses everything.
#include <IOKit/IOBufferMemoryDescriptor.h>
#include <IOKit/IOLib.h>
#include <IOKit/IOUserClient.h>
#include <IOKit/IOMemoryDescriptor.h>
#include <IOKit/graphics/IOAccelerator.h>
#include <libkern/c++/OSDictionary.h>
#include <libkern/c++/OSNumber.h>
#include <libkern/c++/OSString.h>
#include <pexpert/pexpert.h>
#include <sys/proc.h>

#define PROBE_MAX_KEYS 512

class AnathemaMetalProbe : public IOAccelerator {
	OSDeclareDefaultStructors(AnathemaMetalProbe)
	IOLock *lock = nullptr;
	OSDictionary *calls = nullptr;
	IONotifier *gaNotifier = nullptr;
	uint32_t probeMode = 0;
	static bool gaPublished(void *target, void *ref, IOService *ga, IONotifier *n);
	void yieldToDisplayAccelerator(IOService *ga);
public:
	bool start(IOService *provider) override;
	void stop(IOService *provider) override;
	IOReturn newUserClient(task_t owningTask, void *securityID, UInt32 type, OSDictionary *properties,
	                       IOUserClient **handler) override;
	IOReturn newUserClient(task_t owningTask, void *securityID, UInt32 type, IOUserClient **handler) override;
	IOReturn setProperties(OSObject *properties) override;
	void record(const char *what);
	bool answersZero(const char *proc);
};

OSDefineMetaClassAndStructors(AnathemaMetalProbe, IOAccelerator)

class AnathemaMetalProbeUC : public IOUserClient {
	OSDeclareDefaultStructors(AnathemaMetalProbeUC)
	AnathemaMetalProbe *owner = nullptr;
	UInt32 ucType = 0;
	int pid = 0;
	char proc[24] = {};
	unsigned logged = 0;
	void note(const char *fmt, ...) __printflike(2, 3);
public:
	bool initWithTask(task_t owningTask, void *securityToken, UInt32 type, OSDictionary *properties) override;
	bool start(IOService *provider) override;
	IOReturn clientClose() override;
	IOReturn externalMethod(uint32_t selector, IOExternalMethodArguments *args, IOExternalMethodDispatch *dispatch,
	                        OSObject *target, void *reference) override;
	IOReturn clientMemoryForType(UInt32 type, IOOptionBits *options, IOMemoryDescriptor **memory) override;
	IOReturn registerNotificationPort(mach_port_t port, UInt32 type, io_user_reference_t refCon) override;
	IOReturn registerNotificationPort(mach_port_t port, UInt32 type, UInt32 refCon) override;
	IOReturn connectClient(IOUserClient *client) override;
	IOExternalTrap *getTargetAndTrapForIndex(IOService **targetP, UInt32 index) override;
	IOReturn setProperties(OSObject *properties) override;
};

OSDefineMetaClassAndStructors(AnathemaMetalProbeUC, IOUserClient)

static const char *probeClassFor(uint32_t mode)
{
	switch (mode) {
	case 1: return "AnathemaProbeDeviceA";
	case 2: return "AnathemaProbeDeviceB";
	default: return nullptr;
	}
}

bool AnathemaMetalProbe::start(IOService *provider)
{
	// anametal=1: the Metal layer (AnathemaMetal.bundle, opt-in per process, see its gate.m); anametal=2: the same
	// without the UI gate (lite profile only);
	// anaprobe=N: the probe bundle. Neither: no Metal accelerator at all (the default).
	uint32_t mode = 0, metal = 0;
	PE_parse_boot_argn("anametal", &metal, sizeof metal);
	if ((!PE_parse_boot_argn("anaprobe", &mode, sizeof mode) || mode == 0) && !metal)
		return false;
	if (metal && !mode) { // an AnathemaGA already naming the plugin: the Metal device is there (see below)
		bool there = false;
		if (OSIterator *it = getMatchingServices(serviceMatching("AnathemaGA"))) {
			while (IOService *ga = OSDynamicCast(IOService, it->getNextObject())) {
				OSString *p = OSDynamicCast(OSString, ga->getProperty("MetalPluginName"));
				there = there || (p && p->isEqualTo("AnathemaMetal"));
			}
			it->release();
		}
		if (there) {
			IOLog("anathema-mprobe: AnathemaGA names the Metal plugin: no device-less accelerator\n");
			return false;
		}
	}
	if (!IOAccelerator::start(provider))
		return false;
	lock = IOLockAlloc();
	calls = OSDictionary::withCapacity(64);
	probeMode = mode;
	if (metal) {
		// WindowServer pairs a display with the IOAccelerator under the display's own PCI device (GPUWrangler); when
		// that accelerator (AnathemaGA, virtio-gpu) names the Metal plugin itself, the Metal device belongs there and
		// this device-less one steps aside. Without an AnathemaGA (gpu=std, lavapipe) the plugin stays here.
		setProperty("MetalPluginName", "AnathemaMetal");
		setProperty("MetalPluginClassName", "AnathemaMetalDevice");
	} else {
		setProperty("MetalPluginName", "AnathemaMetalProbe");
		if (const char *cls = probeClassFor(mode))
			setProperty("MetalPluginClassName", cls);
	}
	// what Apple's accelerators and the 27.3 compatibility registry show; values are placeholders
	OSDictionary *stats = OSDictionary::withCapacity(2);
	if (stats) {
		OSNumber *f = OSNumber::withNumber(1ULL << 30, 64), *u = OSNumber::withNumber(0ULL, 64);
		if (f) { stats->setObject("vramFreeBytes", f); f->release(); }
		if (u) { stats->setObject("vramUsedBytes", u); u->release(); }
		setProperty("PerformanceStatistics", stats);
		stats->release();
	}
	setProperty("VRAM,totalMB", 1024ULL, 32);
	setProperty("ProbeMode", (unsigned long long)mode, 32);
	IOLog("anathema-mprobe: start (mode %u, class %s), registry id 0x%llx\n", mode, probeClassFor(mode) ?: "(none)",
	      getRegistryEntryID());
	registerService();
	if (metal && !mode) // an AnathemaGA published later takes over
		gaNotifier = addMatchingNotification(gIOPublishNotification, serviceMatching("AnathemaGA"), gaPublished, this, nullptr, 0);
	return true;
}

void AnathemaMetalProbe::stop(IOService *provider)
{
	if (gaNotifier) {
		gaNotifier->remove();
		gaNotifier = nullptr;
	}
	IOAccelerator::stop(provider);
}

bool AnathemaMetalProbe::gaPublished(void *target, void *, IOService *ga, IONotifier *)
{
	((AnathemaMetalProbe *)target)->yieldToDisplayAccelerator(ga);
	return true;
}

void AnathemaMetalProbe::yieldToDisplayAccelerator(IOService *ga)
{
	OSString *plugin = OSDynamicCast(OSString, ga->getProperty("MetalPluginName"));
	if (!plugin || !plugin->isEqualTo("AnathemaMetal"))
		return;
	IOLog("anathema-mprobe: %s (registry id 0x%llx) names the Metal plugin: this accelerator leaves\n",
	      ga->getName(), ga->getRegistryEntryID());
	removeProperty("MetalPluginName");
	removeProperty("MetalPluginClassName");
	setProperty("MetalPluginOn", ga->getName());
	terminate(); // no second (display-less) GPU in WindowServer's list
}

// one line per distinct call shape, with a count: the registry shows what was asked even when the log is gone
void AnathemaMetalProbe::record(const char *what)
{
	if (!lock || !calls)
		return;
	IOLockLock(lock);
	OSNumber *n = OSDynamicCast(OSNumber, calls->getObject(what));
	if (n)
		n->addValue(1);
	else if (calls->getCount() < PROBE_MAX_KEYS) {
		OSNumber *one = OSNumber::withNumber(1ULL, 32);
		if (one) { calls->setObject(what, one); one->release(); }
	}
	OSDictionary *copy = OSDictionary::withDictionary(calls);
	IOLockUnlock(lock);
	if (copy) {
		setProperty("ProbeCalls", copy);
		copy->release();
	}
}

IOReturn AnathemaMetalProbe::newUserClient(task_t owningTask, void *securityID, UInt32 type, OSDictionary *properties,
                                           IOUserClient **handler)
{
	char name[24] = {};
	proc_selfname(name, sizeof name);
	char what[96];
	snprintf(what, sizeof what, "open %s type %u%s", name, (unsigned)type, properties ? " +props" : "");
	IOLog("anathema-mprobe: newUserClient pid %d %s type %u props %p\n", proc_selfpid(), name, (unsigned)type, properties);
	record(what);
	AnathemaMetalProbeUC *uc = new AnathemaMetalProbeUC;
	if (!uc)
		return kIOReturnNoMemory;
	if (!uc->initWithTask(owningTask, securityID, type, properties) || !uc->attach(this) || !uc->start(this)) {
		uc->detach(this);
		uc->release();
		return kIOReturnError;
	}
	*handler = uc;
	return kIOReturnSuccess;
}

IOReturn AnathemaMetalProbe::newUserClient(task_t owningTask, void *securityID, UInt32 type, IOUserClient **handler)
{
	return newUserClient(owningTask, securityID, type, nullptr, handler);
}

// lets root switch the named plugin and class without a reboot; nothing else is writable
IOReturn AnathemaMetalProbe::setProperties(OSObject *properties)
{
	OSDictionary *d = OSDynamicCast(OSDictionary, properties);
	char name[24] = {};
	proc_selfname(name, sizeof name);
	if (!d)
		return kIOReturnBadArgument;
	if (IOUserClient::clientHasPrivilege(current_task(), kIOClientPrivilegeAdministrator) != kIOReturnSuccess) {
		IOLog("anathema-mprobe: setProperties from %s refused (not root)\n", name);
		return kIOReturnNotPrivileged;
	}
	static const char *const keys[] = {"MetalPluginName", "MetalPluginClassName", "ProbeAnswer", "ProbeAnswerProcess"};
	bool any = false;
	for (const char *k : keys) {
		OSObject *v = d->getObject(k);
		if (OSString *s = OSDynamicCast(OSString, v)) {
			if (s->getLength() == 0)
				removeProperty(k);
			else
				setProperty(k, s);
			IOLog("anathema-mprobe: %s set %s = '%s'\n", name, k, s->getCStringNoCopy());
			any = true;
		}
	}
	char what[96];
	snprintf(what, sizeof what, "setProperties %s %s", name, any ? "ok" : "ignored");
	record(what);
	return any ? kIOReturnSuccess : kIOReturnUnsupported;
}

bool AnathemaMetalProbe::answersZero(const char *proc)
{
	OSString *mode = OSDynamicCast(OSString, getProperty("ProbeAnswer"));
	if (!mode || !mode->isEqualTo("zero"))
		return false;
	OSString *who = OSDynamicCast(OSString, getProperty("ProbeAnswerProcess"));
	return who ? who->isEqualTo(proc) : !strncmp(proc, "mtlprobe", 8);
}

// ---- the user client: logs everything, refuses everything (or answers zeros, see ProbeAnswer) ------------------------------------------------

void AnathemaMetalProbeUC::note(const char *fmt, ...)
{
	char what[160];
	int n = snprintf(what, sizeof what, "%s t%u ", proc, (unsigned)ucType);
	va_list ap;
	va_start(ap, fmt);
	if (n > 0 && n < (int)sizeof what)
		vsnprintf(what + n, sizeof what - n, fmt, ap);
	va_end(ap);
	if (logged++ < 200)
		IOLog("anathema-mprobe: [%d] %s\n", pid, what);
	if (owner)
		owner->record(what);
}

bool AnathemaMetalProbeUC::initWithTask(task_t owningTask, void *securityToken, UInt32 type, OSDictionary *properties)
{
	if (!IOUserClient::initWithTask(owningTask, securityToken, type, properties))
		return false;
	ucType = type;
	pid = proc_selfpid();
	proc_selfname(proc, sizeof proc);
	return true;
}

bool AnathemaMetalProbeUC::start(IOService *provider)
{
	owner = OSDynamicCast(AnathemaMetalProbe, provider);
	return owner && IOUserClient::start(provider);
}

IOReturn AnathemaMetalProbeUC::clientClose()
{
	note("close");
	terminate();
	return kIOReturnSuccess;
}

IOReturn AnathemaMetalProbeUC::externalMethod(uint32_t selector, IOExternalMethodArguments *a,
                                              IOExternalMethodDispatch *, OSObject *, void *)
{
	// shape: scalars in/out, struct in/out sizes (inline or by descriptor), async or not
	uint32_t sin = a->structureInputDescriptor ? (uint32_t)a->structureInputDescriptor->getLength() : a->structureInputSize;
	uint32_t sout = a->structureOutputDescriptor ? a->structureOutputDescriptorSize : a->structureOutputSize;
	note("sel %u sc %u/%u st %u%s/%u%s%s", selector, a->scalarInputCount, a->scalarOutputCount, sin,
	     a->structureInputDescriptor ? "d" : "", sout, a->structureOutputDescriptor ? "d" : "",
	     a->asyncWakePort ? " async" : "");
	if (logged <= 200) {
		// first scalars and struct bytes: enough to tell a version or a size field from a handle
		char hex[3 * 32 + 1] = {};
		if (a->structureInput && a->structureInputSize) {
			const uint8_t *p = (const uint8_t *)a->structureInput;
			uint32_t n = a->structureInputSize < 32 ? a->structureInputSize : 32;
			for (uint32_t i = 0; i < n; i++)
				snprintf(hex + 3 * i, 4, "%02x ", p[i]);
		}
		IOLog("anathema-mprobe: [%d]   scalars %llx %llx %llx %llx struct %s\n", pid,
		      a->scalarInputCount > 0 ? a->scalarInput[0] : 0ULL, a->scalarInputCount > 1 ? a->scalarInput[1] : 0ULL,
		      a->scalarInputCount > 2 ? a->scalarInput[2] : 0ULL, a->scalarInputCount > 3 ? a->scalarInput[3] : 0ULL, hex);
	}
	if (!owner || !owner->answersZero(proc))
		return kIOReturnUnsupported;
	for (uint32_t i = 0; i < a->scalarOutputCount; i++)
		a->scalarOutput[i] = 0;
	if (a->structureOutput && a->structureOutputSize)
		bzero(a->structureOutput, a->structureOutputSize);
	if (a->structureOutputDescriptor) {
		static const uint8_t zeros[256] = {};
		for (uint64_t off = 0; off < a->structureOutputDescriptorSize; off += sizeof zeros)
			a->structureOutputDescriptor->writeBytes(off, zeros,
			    a->structureOutputDescriptorSize - off < sizeof zeros ? a->structureOutputDescriptorSize - off : sizeof zeros);
	}
	return kIOReturnSuccess;
}

IOReturn AnathemaMetalProbeUC::clientMemoryForType(UInt32 type, IOOptionBits *options, IOMemoryDescriptor **memory)
{
	note("memory type %u", (unsigned)type);
	if (!owner || !owner->answersZero(proc) || !memory)
		return kIOReturnUnsupported;
	IOBufferMemoryDescriptor *b =
	    IOBufferMemoryDescriptor::withOptions(kIODirectionInOut | kIOMemoryKernelUserShared, 64 * 1024, page_size);
	if (!b)
		return kIOReturnNoMemory;
	bzero(b->getBytesNoCopy(), 64 * 1024);
	if (options)
		*options = 0;
	*memory = b;	// the caller releases it when the mapping goes
	return kIOReturnSuccess;
}

IOReturn AnathemaMetalProbeUC::registerNotificationPort(mach_port_t, UInt32 type, io_user_reference_t refCon)
{
	note("notify type %u ref %llx", (unsigned)type, (unsigned long long)refCon);
	return owner && owner->answersZero(proc) ? kIOReturnSuccess : kIOReturnUnsupported;
}

IOReturn AnathemaMetalProbeUC::registerNotificationPort(mach_port_t, UInt32 type, UInt32 refCon)
{
	note("notify32 type %u ref %x", (unsigned)type, (unsigned)refCon);
	return kIOReturnUnsupported;
}

IOReturn AnathemaMetalProbeUC::connectClient(IOUserClient *client)
{
	note("connect %s", client ? client->getMetaClass()->getClassName() : "null");
	return kIOReturnUnsupported;
}

IOExternalTrap *AnathemaMetalProbeUC::getTargetAndTrapForIndex(IOService **, UInt32 index)
{
	note("trap %u", (unsigned)index);
	return nullptr;
}

IOReturn AnathemaMetalProbeUC::setProperties(OSObject *properties)
{
	OSDictionary *d = OSDynamicCast(OSDictionary, properties);
	note("setProperties %u keys", d ? d->getCount() : 0);
	return kIOReturnUnsupported;
}

// AnathemaHSW's AnathemaGPU interface: NVClean's user client (NVClean/src/kext/gpuclient.cpp, with its limits, sync objects and
// surface fences, built unchanged under other class names: build.sh) on accel_hsw.cpp.
// For our own test programs only: root, and boot arguments anhsw=1 anhswclient=1, until it is decided otherwise. anhswclient=2, for our test VM: WindowServer's
// user as well.
// SPDX-License-Identifier: MIT
#include <IOKit/IOUserClient.h>
#include <sys/kauth.h>
#include <sys/random.h>
#include <sys/sysctl.h>
#include "../NVClean/src/kext/kext.h"           // class NVCleanGPU, here HSWGpuBase
#include "../NVClean/src/kext/scantwin.h"
#include "../NVClean/src/accel.h"
#include "gpu.h"
#include "accel_hsw.h"

// ---- what NVClean's files ask of its OS layer (mk.h)
void mk_log(const char *f, ...) { char b[256]; va_list a; va_start(a, f); vsnprintf(b, sizeof b, f, a); va_end(a); IOLog("AnathemaHSW: %s\n", b); }
void mk_trace_error(const char *f, ...) { char b[256]; va_list a; va_start(a, f); vsnprintf(b, sizeof b, f, a); va_end(a); IOLog("AnathemaHSW: error: %s\n", b); }
uint64_t mk_boot_arg(const char *name, uint64_t def) { uint64_t v = 0; return PE_parse_boot_argn(name, &v, sizeof v) ? v : def; }
uint64_t mk_now_ns(void) { uint64_t t; absolutetime_to_nanoseconds(mach_absolute_time(), &t); return t; }
uint64_t mk_memory_size(void) { uint64_t v = 0; size_t n = sizeof v; return sysctlbyname("hw.memsize", &v, &n, nullptr, 0) ? 4ull << 30 : v; }
void mk_random(void *p, size_t n) { read_random(p, (u_int)n); }
void mk_stack_mark(void) {}
uint32_t mk_stack_low(void) { return 0; }
struct ThreadStart { mk_thread_fn *fn; void *arg; };
static void threadMain(void *p, wait_result_t) { ThreadStart s = *(ThreadStart *)p; IOFree(p, sizeof s); s.fn(s.arg); }
int mk_thread_start(mk_thread_fn *fn, void *arg)
{
	ThreadStart *s = (ThreadStart *)IOMalloc(sizeof *s);
	thread_t t;
	if (!s) return -1;
	*s = ThreadStart{fn, arg};
	if (kernel_thread_start(threadMain, s, &t) != KERN_SUCCESS) { IOFree(s, sizeof *s); return -1; }
	thread_deallocate(t);
	return 0;
}
// Public xnu, osfmk/x86_64/pmap.h (not in the SDK's headers): is the page in one of the ranges of memory the machine started with?
extern "C" boolean_t pmap_valid_page(ppnum_t);
bool agpu_is_ram(uint64_t phys) { return !(phys >> 39) && pmap_valid_page((ppnum_t)(phys >> 12)); }
// the display is AnathemaFB's: no twins
IOReturn scan_twin(const void *, uint32_t, uint32_t, nvc_accel_conn *, uint64_t, uint64_t, uint32_t, uint64_t *) { return kIOReturnUnsupported; }
void scan_twin_gone(const void *) {}

// ---- the service that programs find
OSDefineMetaClassAndStructors(HSWGpuBase, IOService)
bool HSWGpuBase::begin(UpFn, void *) { return up = true; }
void HSWGpuBase::end() { up = false; }
void HSWGpuBase::free() { IOService::free(); }

class AnathemaHSWGPU : public HSWGpuBase {
	OSDeclareDefaultStructors(AnathemaHSWGPU)
public:
	IOReturn newUserClient(task_t task, void *id, UInt32 type, OSDictionary *p, IOUserClient **out) override
	{
		const kauth_cred_t c = kauth_cred_get();
		if (!hswMayOpen(mk_boot_arg("anhswclient", 0), kauth_cred_getuid(c), kauth_cred_getruid(c), kauth_cred_getsvuid(c))) return kIOReturnNotPrivileged;
		return HSWGpuBase::newUserClient(task, id, type, p, out);
	}
};
OSDefineMetaClassAndStructors(AnathemaHSWGPU, HSWGpuBase)

IOService *hswGpuPublish(IOService *owner)
{
	if (!mk_boot_arg("anhswclient", 0)) return nullptr;
	AnathemaHSWGPU *g = OSTypeAlloc(AnathemaHSWGPU);
	if (!g || !gpuclient_init() || !g->init()) { OSSafeReleaseNULL(g); return nullptr; }
	if (!g->attach(owner)) { g->release(); return nullptr; }
	if (!g->start(owner)) { g->detach(owner); g->release(); return nullptr; }
	g->begin(nullptr, nullptr);
	g->setProperty(AGPU_SERVICE_PROPERTY, AGPU_ABI_MAJOR, 32);
	g->registerService();
	if (mk_boot_arg("anhswclient", 0) == HSW_CLIENT_DESKTOP) mk_log("user client for our own tests, open to root AND WindowServer's user 88 (anhswclient=2): a relaxed check, for a test VM only. Batches are copied and checked");
	else mk_log("user client for our own tests, root only (anhswclient=1). Batches are copied and checked");
	return g;
}
void hswGpuGone(IOService *g) { if (g) { ((AnathemaHSWGPU *)g)->end(); g->terminate(); g->release(); } }

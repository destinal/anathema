// Has a process started by launchd a Metal device? Exit status 0: yes, 1: no, 2: could not ask. anathema-nogpu.sh
// (../pipeline/guest) runs it once at boot, as root.
//
// Asking Metal itself is the only answer that covers every case: no accelerator, an accelerator without the Metal
// layer installed, one whose Vulkan device is the host's CPU (the layer's gate turns it away in user space, the kernel
// cannot see it), and drivers that are not ours. ANATHEMA_METAL_ASK keeps the gate from turning Metal off for the boot
// (tools/m27/metal/runtime/gate.m, turnOffOnCPU): that is WindowServer's to do, because it has to restart right after.
//
// No SDK needed: the few declarations are written out here, and libSystem.tbd lists the symbols (build.sh).
void *dlopen(const char *, int);
void *dlsym(void *, const char *);
int setenv(const char *, const char *, int);
void _exit(int) __attribute__((noreturn));
unsigned alarm(unsigned);
void (*signal(int, void (*)(int)))(int);
enum { NOW = 2, ALRM = 14 };

static void late(int s) { (void)s; _exit(2); }

int main(void) {
	signal(ALRM, late);
	alarm(60); // a busy boot: 20 s were too few for a Venus device on the host's CPU
	setenv("ANATHEMA_METAL_ASK", "1", 1);
	// Metal names a default device only in a process that has CoreGraphics loaded
	void *cg = dlopen("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics", NOW);
	void *mtl = dlopen("/System/Library/Frameworks/Metal.framework/Metal", NOW);
	void *(*device)(void) = mtl ? (void *(*)(void))dlsym(mtl, "MTLCreateSystemDefaultDevice") : 0;
	if (!cg || !device) _exit(2);
	// no clean-up: the process ends here, and a driver's exit handlers have nothing to say
	_exit(device() ? 0 : 1);
}

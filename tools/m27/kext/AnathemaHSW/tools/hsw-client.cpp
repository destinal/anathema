// hsw-client [CLIENTS [SECONDS]]: AnathemaHSW's user client from a program in macOS, as root, booted with anhsw=1 anhswclient=1.
// Each client is a process of its own with the same addresses: adds up 4096 numbers with the execution units (4096, 256, 16, 1) and
// checks the sum, over and over, and that addresses only the others use hold nothing of theirs. build: build_client.sh. MIT licence.
#define HGT_TESTS
#include <stdint.h>
#include "../tests/rectjob.h"
#include "../../NVClean/src/uapi/AnathemaGPU.h"
extern "C" {
#include <mach/mach.h>
#include <mach/mach_time.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
typedef mach_port_t io_object_t;
void *IOServiceMatching(const char *name);
io_object_t IOServiceGetMatchingService(mach_port_t, void *);
kern_return_t IOServiceOpen(io_object_t, mach_port_t, uint32_t, io_object_t *);
kern_return_t IOServiceClose(io_object_t);
kern_return_t IOConnectCallMethod(mach_port_t, uint32_t, const uint64_t *, uint32_t, const void *, size_t, uint64_t *, uint32_t *, void *, size_t *);
kern_return_t IOConnectMapMemory64(io_object_t, uint32_t, mach_port_t, uint64_t *, uint64_t *, uint32_t);
pid_t fork(void); pid_t waitpid(pid_t, int *, int);
}
static io_object_t C;
static int me;
static uint32_t call(uint32_t sel, const void *si, size_t sil, void *so = nullptr, size_t sol = 0, const uint64_t *in = nullptr, uint32_t nin = 0, uint64_t *out = nullptr, uint32_t nout = 0)
{
	uint32_t n = nout; size_t l = sol;
	return (uint32_t)IOConnectCallMethod(C, sel, in, nin, si, sil, out, out ? &n : nullptr, so, so ? &l : nullptr);
}
#define MUST(x) do { uint32_t e_ = (x); if (e_) { printf("client %d: line %d: 0x%x\n", me, __LINE__, e_); return 1; } } while (0)
static uint32_t *bo(uint64_t size, uint64_t va)
{
	agpu_bo_new n; memset(&n, 0, sizeof n); n.info.domain = AGPU_BO_DOMAIN_GART | AGPU_BO_DOMAIN_MAPPABLE; n.info.size = size;
	uint64_t a = 0, l = 0;
	if (uint32_t e = call(AGPU_BO_NEW, &n, sizeof n, &n, sizeof n)) { printf("client %d: BO_NEW 0x%x\n", me, e); return nullptr; }
	if (int e = IOConnectMapMemory64(C, (uint32_t)n.info.map_handle, mach_task_self(), &a, &l, 1)) { printf("client %d: map 0x%x\n", me, e); return nullptr; }
	agpu_vm_bind_op op = {AGPU_VM_BIND_OP_MAP, 0, n.info.handle, 0, va, 0, size};
	agpu_vm_bind b; memset(&b, 0, sizeof b); b.op_count = 1; b.op_ptr = (uint64_t)&op;
	if (uint32_t e = call(AGPU_VM_BIND, &b, sizeof b)) { printf("client %d: VM_BIND 0x%x\n", me, e); return nullptr; }
	return (uint32_t *)a;
}
static int client(double seconds)
{
	io_object_t s = IOServiceGetMatchingService(0, IOServiceMatching("AnathemaHSWGPU"));
	if (!s) { printf("no AnathemaHSWGPU\n"); return 2; }
	MUST(IOServiceOpen(s, mach_task_self(), AGPU_CLIENT_TYPE, &C));
	uint64_t p = AGPU_PARAM_PCI_DEVICE, dev = 0, sync = 0, zero = 0;
	MUST(call(AGPU_GETPARAM, nullptr, 0, nullptr, 0, &p, 1, &dev, 1));
	agpu_vm_init vi = {1ull << 30, 1 << 20}; MUST(call(AGPU_VM_INIT, &vi, sizeof vi));
	agpu_channel_alloc ca; memset(&ca, 0, sizeof ca); ca.tt_ctxdma_handle = AGPU_ENGINE_RUNLIST_GR; MUST(call(AGPU_CHANNEL_ALLOC, &ca, sizeof ca, &ca, sizeof ca));
	MUST(call(AGPU_SYNC_CREATE, nullptr, 0, nullptr, 0, &zero, 1, &sync, 1));
	// everybody's numbers at the same address, and a page at one that only this client has
	uint32_t *cmd = bo(4096, 0x10000), *tool = bo(4096, 0x20000), *num = bo(32768, 0x400000), *own = bo(4096, 0x500000 + (uint32_t)me * 4096), *seen = bo(65536, 0x600000);
	if (!cmd || !tool || !num || !own || !seen) return 1;
	for (int i = 0; i < 1024; i++) own[i] = 0x5ec20000u + (uint32_t)me;
	copyPair(tool, 0, 0x400000, 0x404000, true); copyPair(tool, 1, 0x404000, 0x405000, true); copyPair(tool, 2, 0x405000, 0x406000, true); copyPair(tool, 3, 0x500000, 0x600000);
	uint32_t *px = bo(1 << 20, 0x800000), *state = bo(4096, 0x30000);
	if (!px || !state) return 1;
	const uint32_t colour = 0xff000000u | (uint32_t)(me & 1 ? 0xff0000 : 0) | (uint32_t)(me & 2 ? 0xff00 : 0) | (uint32_t)(me & 4 ? 0 : 0xff);
	const RectJob rj = {0x800000, 640, 400, 2560, 10 + (uint32_t)me, 20, 600, 380, me & 1 ? 1.f : 0.f, me & 2 ? 1.f : 0.f, me & 4 ? 0.f : 1.f, 1};
	uint64_t rounds = 0, bad = 0, foreign = 0, t0 = mach_absolute_time(), worst = 0;
	while ((double)(mach_absolute_time() - t0) / 1e9 < seconds && !bad && !foreign) {
		rounds++;
		uint32_t want = 0;
		for (uint32_t i = 0; i < 4096; i++) want += num[i] = i * (uint32_t)rounds + (uint32_t)me;
		num[0x6000 / 4] = 0;
		uint32_t *q = copyGroups(cmd, 0x20000, 0, 256); q = copyGroups(q, 0x20000, 1, 16); q = copyGroups(q, 0x20000, 2, 1); q = copyPages(q, 0x20000, 3, 16);
		if (rounds % 16 == 1) { memset(px, 0, 1 << 20); q = rectJob(q, state, 0x30000, rj); }
		*q++ = MI(OP_BATCH_END, 0); *q++ = 0;
		agpu_exec_push push = {0x10000, (uint32_t)((char *)q - (char *)cmd), 0};
		agpu_sync sig = {AGPU_SYNC_TIMELINE, (uint32_t)sync, rounds};
		agpu_exec e; memset(&e, 0, sizeof e); e.channel = (uint32_t)ca.channel; e.push_count = 1; e.push_ptr = (uint64_t)&push; e.sig_count = 1; e.sig_ptr = (uint64_t)&sig;
		uint64_t t = mach_absolute_time(), first = 0;
		MUST(call(AGPU_EXEC, &e, sizeof e));
		struct { agpu_sync_wait w; agpu_sync_point p; } w = {{20000000000ull, AGPU_SYNC_WAIT_ALL, 1}, {(uint32_t)sync, 0, rounds}};
		MUST(call(AGPU_SYNC_WAIT, &w, sizeof w, nullptr, 0, nullptr, 0, &first, 1));
		t = mach_absolute_time() - t; if (t > worst) worst = t;
		if (((volatile uint32_t *)num)[0x6000 / 4] != want) { bad++; printf("client %d round %llu: sum %u, not %u\n", me, (unsigned long long)rounds, num[0x6000 / 4], want); }
		if (rounds % 16 == 1) if (uint32_t w = rectWrong(px, rj, colour)) { bad++; printf("client %d round %llu: %u pixels wrong\n", me, (unsigned long long)rounds, w); }
		for (int i = 0; i < 16; i++) { uint32_t v = ((volatile uint32_t *)seen)[i * 1024]; if (v != (i == me ? 0x5ec20000u + (uint32_t)me : 0)) { foreign++; printf("client %d reads %x at page %d\n", me, v, i); } }
	}
	printf("client %d on 8086:%04x: %llu sums (a filled rectangle with every 16th), %llu wrong, %llu words of others, mean %.0f us, worst %.0f us\n", me, (unsigned)dev, (unsigned long long)rounds, (unsigned long long)bad, (unsigned long long)foreign,
	       (double)(mach_absolute_time() - t0) / 1e3 / (double)rounds, (double)worst / 1e3);
	return bad || foreign || !rounds;
}
int main(int argc, char **argv)
{
	int n = argc > 1 ? atoi(argv[1]) : 1, bad = 0; double s = argc > 2 ? atof(argv[2]) : 2;
	for (me = 0; me < n && me < 16; me++) if (!fork()) { int r = client(s); fflush(stdout); _exit(r); }
	for (int st; waitpid(-1, &st, 0) > 0;) bad += st != 0;
	printf("%s\n", bad ? "FAILED" : "PASSED");
	return bad != 0;
}

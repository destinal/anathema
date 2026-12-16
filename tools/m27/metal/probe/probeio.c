// libprobeio.dylib: logs the IOKit calls of the process it is loaded into at launch (linked by the test program,
// or DYLD_INSERT_LIBRARIES for another process), through dyld's __interpose section: which services Metal and
// IOGPU look for, which registry properties they read, which user clients they open, and every method call on
// them with its argument sizes and result. Black-box: only the public IOKitLib API is wrapped. Logs: plog.h.
#include <CoreFoundation/CoreFoundation.h>
#include <IOKit/IOKitLib.h>
#define PLOG_TAG "io"
#include "plog.h"

#define INTERPOSE(rep, orig)                                                                     \
	__attribute__((used)) static const struct { const void *r; const void *o; } ip_##orig      \
	    __attribute__((section("__DATA,__interpose"))) = {(const void *)rep, (const void *)orig};

static int budget = 3000;	// lines; a runaway loop must not fill the disk

static void cfdesc(CFTypeRef o, char *out, size_t len)
{
	out[0] = 0;
	if (!o) { snprintf(out, len, "NULL"); return; }
	CFStringRef d = CFCopyDescription(o);
	if (d) {
		CFStringGetCString(d, out, len, kCFStringEncodingUTF8);
		CFRelease(d);
	}
	for (char *p = out; *p; p++)
		if (*p == '\n' || *p == '\t') *p = ' ';
}

static void who(io_object_t o, char *out, size_t len)
{
	io_name_t cls = "?";
	uint64_t id = 0;
	IOObjectGetClass(o, cls);
	IORegistryEntryGetRegistryEntryID(o, &id);
	snprintf(out, len, "%s#%llx", cls, (unsigned long long)id);
}

#define CALLER(buf) char buf[1200]; plog_stack(buf, sizeof buf, 1, 5)
#define LOG(...) do { if (budget-- > 0) plog(__VA_ARGS__); } while (0)

// connections we opened, for naming them in later calls
static struct { io_connect_t c; char what[96]; uint32_t type; } conns[64];
static const char *connName(io_connect_t c)
{
	for (int i = 0; i < 64; i++)
		if (conns[i].c == c) return conns[i].what;
	return "?";
}

static CFMutableDictionaryRef my_IOServiceMatching(const char *name)
{
	CALLER(st);
	LOG("IOServiceMatching(\"%s\") from %s", name, st);
	return IOServiceMatching(name);
}
INTERPOSE(my_IOServiceMatching, IOServiceMatching)

static CFMutableDictionaryRef my_IOServiceNameMatching(const char *name)
{
	CALLER(st);
	LOG("IOServiceNameMatching(\"%s\") from %s", name, st);
	return IOServiceNameMatching(name);
}
INTERPOSE(my_IOServiceNameMatching, IOServiceNameMatching)

static CFMutableDictionaryRef my_IORegistryEntryIDMatching(uint64_t id)
{
	CALLER(st);
	LOG("IORegistryEntryIDMatching(0x%llx) from %s", (unsigned long long)id, st);
	return IORegistryEntryIDMatching(id);
}
INTERPOSE(my_IORegistryEntryIDMatching, IORegistryEntryIDMatching)

static io_service_t my_IOServiceGetMatchingService(mach_port_t mp, CFDictionaryRef m)
{
	char d[600], w[128] = "none";
	cfdesc(m, d, sizeof d);	// before the call: it consumes the dictionary
	CALLER(st);
	io_service_t s = IOServiceGetMatchingService(mp, m);
	if (s) who(s, w, sizeof w);
	LOG("IOServiceGetMatchingService(%s) = %s from %s", d, w, st);
	return s;
}
INTERPOSE(my_IOServiceGetMatchingService, IOServiceGetMatchingService)

static kern_return_t my_IOServiceGetMatchingServices(mach_port_t mp, CFDictionaryRef m, io_iterator_t *it)
{
	char d[600];
	cfdesc(m, d, sizeof d);
	CALLER(st);
	kern_return_t r = IOServiceGetMatchingServices(mp, m, it);
	LOG("IOServiceGetMatchingServices(%s) = 0x%x from %s", d, r, st);
	return r;
}
INTERPOSE(my_IOServiceGetMatchingServices, IOServiceGetMatchingServices)

static kern_return_t my_IOServiceAddMatchingNotification(IONotificationPortRef p, const char *type, CFDictionaryRef m,
                                                         IOServiceMatchingCallback cb, void *ref, io_iterator_t *it)
{
	char d[600];
	cfdesc(m, d, sizeof d);
	CALLER(st);
	kern_return_t r = IOServiceAddMatchingNotification(p, type, m, cb, ref, it);
	LOG("IOServiceAddMatchingNotification(%s, %s) = 0x%x from %s", type, d, r, st);
	return r;
}
INTERPOSE(my_IOServiceAddMatchingNotification, IOServiceAddMatchingNotification)

static io_object_t my_IOIteratorNext(io_iterator_t it)
{
	io_object_t o = IOIteratorNext(it);
	if (o) {
		char w[128];
		who(o, w, sizeof w);
		LOG("IOIteratorNext -> %s", w);
	}
	return o;
}
INTERPOSE(my_IOIteratorNext, IOIteratorNext)

static CFTypeRef my_IORegistryEntryCreateCFProperty(io_registry_entry_t e, CFStringRef key, CFAllocatorRef a, IOOptionBits o)
{
	CFTypeRef v = IORegistryEntryCreateCFProperty(e, key, a, o);
	char k[128] = "", w[128], d[300];
	CFStringGetCString(key, k, sizeof k, kCFStringEncodingUTF8);
	who(e, w, sizeof w);
	cfdesc(v, d, sizeof d);
	CALLER(st);
	LOG("IORegistryEntryCreateCFProperty(%s, \"%s\") = %s from %s", w, k, d, st);
	return v;
}
INTERPOSE(my_IORegistryEntryCreateCFProperty, IORegistryEntryCreateCFProperty)

static CFTypeRef my_IORegistryEntrySearchCFProperty(io_registry_entry_t e, const char *plane, CFStringRef key,
                                                    CFAllocatorRef a, IOOptionBits o)
{
	CFTypeRef v = IORegistryEntrySearchCFProperty(e, plane, key, a, o);
	char k[128] = "", w[128], d[300];
	CFStringGetCString(key, k, sizeof k, kCFStringEncodingUTF8);
	who(e, w, sizeof w);
	cfdesc(v, d, sizeof d);
	CALLER(st);
	LOG("IORegistryEntrySearchCFProperty(%s, %s, \"%s\", 0x%x) = %s from %s", w, plane, k, o, d, st);
	return v;
}
INTERPOSE(my_IORegistryEntrySearchCFProperty, IORegistryEntrySearchCFProperty)

static kern_return_t my_IORegistryEntryCreateCFProperties(io_registry_entry_t e, CFMutableDictionaryRef *p,
                                                          CFAllocatorRef a, IOOptionBits o)
{
	char w[128];
	who(e, w, sizeof w);
	CALLER(st);
	kern_return_t r = IORegistryEntryCreateCFProperties(e, p, a, o);
	LOG("IORegistryEntryCreateCFProperties(%s) = 0x%x from %s", w, r, st);
	return r;
}
INTERPOSE(my_IORegistryEntryCreateCFProperties, IORegistryEntryCreateCFProperties)

static boolean_t my_IOObjectConformsTo(io_object_t o, const char *cls)
{
	boolean_t r = IOObjectConformsTo(o, cls);
	char w[128];
	who(o, w, sizeof w);
	CALLER(st);
	LOG("IOObjectConformsTo(%s, %s) = %d from %s", w, cls, r, st);
	return r;
}
INTERPOSE(my_IOObjectConformsTo, IOObjectConformsTo)

static kern_return_t my_IOServiceOpen(io_service_t s, task_port_t t, uint32_t type, io_connect_t *c)
{
	char w[128];
	who(s, w, sizeof w);
	CALLER(st);
	kern_return_t r = IOServiceOpen(s, t, type, c);
	LOG("IOServiceOpen(%s, type %u) = 0x%x conn 0x%x from %s", w, type, r, r ? 0 : *c, st);
	if (!r) {
		for (int i = 0; i < 64; i++)
			if (!conns[i].c) {
				conns[i].c = *c;
				conns[i].type = type;
				snprintf(conns[i].what, sizeof conns[i].what, "%s/t%u", w, type);
				break;
			}
	}
	return r;
}
INTERPOSE(my_IOServiceOpen, IOServiceOpen)

static kern_return_t my_IOServiceClose(io_connect_t c)
{
	LOG("IOServiceClose(%s)", connName(c));
	for (int i = 0; i < 64; i++)
		if (conns[i].c == c) conns[i].c = 0;
	return IOServiceClose(c);
}
INTERPOSE(my_IOServiceClose, IOServiceClose)

static void hex(const void *p, size_t n, char *out, size_t len)
{
	out[0] = 0;
	size_t w = 0;
	for (size_t i = 0; p && i < n && i < 48 && w + 4 < len; i++)
		w += snprintf(out + w, len - w, "%02x", ((const uint8_t *)p)[i]);
}

static kern_return_t my_IOConnectCallMethod(mach_port_t c, uint32_t sel, const uint64_t *in, uint32_t inCnt,
                                            const void *inS, size_t inSCnt, uint64_t *out, uint32_t *outCnt,
                                            void *outS, size_t *outSCnt)
{
	uint32_t oc = outCnt ? *outCnt : 0;
	size_t os = outSCnt ? *outSCnt : 0;
	char h[120];
	hex(inS, inSCnt, h, sizeof h);
	CALLER(st);
	kern_return_t r = IOConnectCallMethod(c, sel, in, inCnt, inS, inSCnt, out, outCnt, outS, outSCnt);
	LOG("IOConnectCallMethod(%s, sel %u, scalars %u [%llx %llx %llx], struct %zu [%s], out %u/%zu) = 0x%x from %s",
	    connName(c), sel, inCnt, inCnt > 0 ? in[0] : 0ULL, inCnt > 1 ? in[1] : 0ULL, inCnt > 2 ? in[2] : 0ULL, inSCnt, h,
	    oc, os, r, st);
	return r;
}
INTERPOSE(my_IOConnectCallMethod, IOConnectCallMethod)

static kern_return_t my_IOConnectCallAsyncMethod(mach_port_t c, uint32_t sel, mach_port_t wake, uint64_t *ref,
                                                 uint32_t refCnt, const uint64_t *in, uint32_t inCnt, const void *inS,
                                                 size_t inSCnt, uint64_t *out, uint32_t *outCnt, void *outS,
                                                 size_t *outSCnt)
{
	uint32_t oc = outCnt ? *outCnt : 0;
	size_t os = outSCnt ? *outSCnt : 0;
	CALLER(st);
	kern_return_t r = IOConnectCallAsyncMethod(c, sel, wake, ref, refCnt, in, inCnt, inS, inSCnt, out, outCnt, outS, outSCnt);
	LOG("IOConnectCallAsyncMethod(%s, sel %u, scalars %u, struct %zu, out %u/%zu) = 0x%x from %s", connName(c), sel,
	    inCnt, inSCnt, oc, os, r, st);
	return r;
}
INTERPOSE(my_IOConnectCallAsyncMethod, IOConnectCallAsyncMethod)

static kern_return_t my_IOConnectCallScalarMethod(mach_port_t c, uint32_t sel, const uint64_t *in, uint32_t inCnt,
                                                  uint64_t *out, uint32_t *outCnt)
{
	uint32_t oc = outCnt ? *outCnt : 0;
	CALLER(st);
	kern_return_t r = IOConnectCallScalarMethod(c, sel, in, inCnt, out, outCnt);
	LOG("IOConnectCallScalarMethod(%s, sel %u, scalars %u [%llx %llx], out %u) = 0x%x from %s", connName(c), sel, inCnt,
	    inCnt > 0 ? in[0] : 0ULL, inCnt > 1 ? in[1] : 0ULL, oc, r, st);
	return r;
}
INTERPOSE(my_IOConnectCallScalarMethod, IOConnectCallScalarMethod)

static kern_return_t my_IOConnectCallStructMethod(mach_port_t c, uint32_t sel, const void *inS, size_t inSCnt,
                                                  void *outS, size_t *outSCnt)
{
	size_t os = outSCnt ? *outSCnt : 0;
	char h[120];
	hex(inS, inSCnt, h, sizeof h);
	CALLER(st);
	kern_return_t r = IOConnectCallStructMethod(c, sel, inS, inSCnt, outS, outSCnt);
	LOG("IOConnectCallStructMethod(%s, sel %u, struct %zu [%s], out %zu) = 0x%x from %s", connName(c), sel, inSCnt, h, os,
	    r, st);
	return r;
}
INTERPOSE(my_IOConnectCallStructMethod, IOConnectCallStructMethod)

static kern_return_t my_IOConnectMapMemory64(io_connect_t c, uint32_t type, task_port_t t, mach_vm_address_t *a,
                                             mach_vm_size_t *s, IOOptionBits o)
{
	CALLER(st);
	kern_return_t r = IOConnectMapMemory64(c, type, t, a, s, o);
	LOG("IOConnectMapMemory64(%s, type %u, options 0x%x) = 0x%x size 0x%llx from %s", connName(c), type, o, r,
	    r ? 0ULL : (unsigned long long)*s, st);
	return r;
}
INTERPOSE(my_IOConnectMapMemory64, IOConnectMapMemory64)

static kern_return_t my_IOConnectSetNotificationPort(io_connect_t c, uint32_t type, mach_port_t p, uintptr_t ref)
{
	CALLER(st);
	kern_return_t r = IOConnectSetNotificationPort(c, type, p, ref);
	LOG("IOConnectSetNotificationPort(%s, type %u) = 0x%x from %s", connName(c), type, r, st);
	return r;
}
INTERPOSE(my_IOConnectSetNotificationPort, IOConnectSetNotificationPort)

static kern_return_t my_IOConnectAddClient(io_connect_t c, io_connect_t other)
{
	CALLER(st);
	kern_return_t r = IOConnectAddClient(c, other);
	LOG("IOConnectAddClient(%s, %s) = 0x%x from %s", connName(c), connName(other), r, st);
	return r;
}
INTERPOSE(my_IOConnectAddClient, IOConnectAddClient)

static kern_return_t my_IOConnectSetCFProperties(io_connect_t c, CFTypeRef p)
{
	char d[400];
	cfdesc(p, d, sizeof d);
	CALLER(st);
	kern_return_t r = IOConnectSetCFProperties(c, p);
	LOG("IOConnectSetCFProperties(%s, %s) = 0x%x from %s", connName(c), d, r, st);
	return r;
}
INTERPOSE(my_IOConnectSetCFProperties, IOConnectSetCFProperties)

__attribute__((constructor)) static void probeio_start(void)
{
	plog("libprobeio: IOKit calls of %s (pid %d) are logged", getprogname(), getpid());
}

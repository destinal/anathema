/* the parts of IOKit that anv_anathema_iokit.c uses, for tests on Linux: standin.c answers the calls. MIT */
#pragma once
#include <stdint.h>
#include <stddef.h>
typedef int IOReturn; typedef int kern_return_t; typedef unsigned mach_port_t, io_object_t, io_service_t, io_iterator_t, io_connect_t;
typedef uint64_t mach_vm_address_t, mach_vm_size_t;
#define IO_OBJECT_NULL 0u
#define MACH_PORT_NULL 0u
#define MACH_SEND_INVALID_DEST 0x10000003
#define mach_task_self() 1u
#define kIOMapAnywhere 1u
#define kIOPropertyMatchKey "IOPropertyMatch"
#define E(x) ((int)(0xe0000000u | (x)))
enum { kIOReturnSuccess = 0, kIOReturnNoMemory = E(0x2bd), kIOReturnNoResources = E(0x2be), kIOReturnNoDevice = E(0x2c0),
 kIOReturnNotPrivileged = E(0x2c1), kIOReturnNotPermitted = E(0x2e2), kIOReturnBadArgument = E(0x2c2), kIOReturnExclusiveAccess = E(0x2c5), kIOReturnUnsupported = E(0x2c7),
 kIOReturnBusy = E(0x2d5), kIOReturnTimeout = E(0x2d6), kIOReturnNotReady = E(0x2d8), kIOReturnNotAttached = E(0x2d9),
 kIOReturnAborted = E(0x2eb), kIOReturnNotFound = E(0x2f0) };
#undef E
#ifdef __cplusplus
extern "C" {
#endif
void *IOServiceMatching(const char *); void *IORegistryEntryIDMatching(uint64_t);
int IOServiceGetMatchingServices(unsigned, void *, unsigned *); unsigned IOServiceGetMatchingService(unsigned, void *);
unsigned IOIteratorNext(unsigned); int IOObjectRelease(unsigned); int IORegistryEntryGetRegistryEntryID(unsigned, uint64_t *);
int IOServiceOpen(unsigned, unsigned, uint32_t, unsigned *); int IOServiceClose(unsigned);
int IOConnectCallMethod(unsigned, uint32_t, const uint64_t *, uint32_t, const void *, size_t, uint64_t *, uint32_t *, void *, size_t *);
int IOConnectMapMemory64(unsigned, uint32_t, unsigned, uint64_t *, uint64_t *, uint32_t); int IOConnectUnmapMemory64(unsigned, uint32_t, unsigned, uint64_t);
#ifdef __cplusplus
}
#endif

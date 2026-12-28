// SPDX-License-Identifier: MIT
// drivers.h: which Vulkan drivers the Metal layer uses, for gate.m and vk.mm.
// The layer runs inside other people's programs, Apple's included, some of which may do more than the user's other programs
// (read every file, use the camera, keychain items of their own) or belong to root or WindowServer. So the code it brings along must
// be ours and nobody else's: the drivers come from one folder that only root can write, by their paths. Khronos' loader is not
// used here: it also takes drivers and layers from environment variables, the home folder and /usr/local. (It stays installed
// for programs that use Vulkan themselves.)
#pragma once
#include <dirent.h>
#include <dlfcn.h>
#include <errno.h>
#include <limits.h>
#include <libproc.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/acl.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <unistd.h>
#include <vulkan/vulkan.h>
#include <vulkan/vk_icd.h>
#include <crt_externs.h>

// The folder carries the mark of the sources (mark.sh; build-macos.sh gives it), as AnathemaAccel expects it: only the
// drivers of this very build are used.
#ifndef ANA_METAL_MARK
#error "ANA_METAL_MARK is missing: tools/m27/metal/mark.sh prints it"
#endif
#ifdef __cplusplus
static_assert(sizeof ANA_METAL_MARK == 17, "the mark is 16 hex digits");
#else
_Static_assert(sizeof ANA_METAL_MARK == 17, "the mark is 16 hex digits");
#endif
// This name is all there is: no search for other folders, no way back to one without the mark or with an older one.
// It lies in the layer's bundle, where Apple's own graphics drivers are too: the profiles of WebKit's GPU process and others let
// a program read and run code from /System/Library/Extensions, but only see that there is something in most of /Library.
#define ANA_DRIVER_ROOT "/System/Library/Extensions/AnathemaMetal-" ANA_METAL_MARK ".bundle/Contents/Resources/Vulkan"
#define ANA_DRIVER_DIR ANA_DRIVER_ROOT "/lib"
#define ANA_MAX_DRIVERS 8

#ifdef __cplusplus
extern "C" int csops(pid_t pid, unsigned int ops, void *data, size_t size);
#else
int csops(pid_t pid, unsigned int ops, void *data, size_t size);
#endif

// why the first driver (or the folder) was left out, for the log: a developer's install made without sudo must not look like
// "no graphics card"
static char anaRefused[PATH_MAX + 300];

static inline bool anaRefuse(const char *path, const char *what)
{
	if (!anaRefused[0])
		snprintf(anaRefused, sizeof anaRefused, "%s %s%s", path, what, !strcmp(what, "is missing") ? "" :
		         "; drivers are only taken from where nobody but root may write: install Anathema's graphics files again");
	return false;
}

static inline bool anaOnlyRootWritesOne(const char *path)
{
	struct stat st;
	if (lstat(path, &st))
		return anaRefuse(path, errno == ENOENT ? "is missing" : strerror(errno));
	if (!(S_ISDIR(st.st_mode) || S_ISREG(st.st_mode)))
		return anaRefuse(path, "is a link or something else that is no file or folder");
	if (st.st_uid != 0)
		return anaRefuse(path, "does not belong to root");
	if (st.st_mode & (S_IWGRP | S_IWOTH))
		return anaRefuse(path, "may be written by others than root");
	acl_t acl = acl_get_link_np(path, ACL_TYPE_EXTENDED);
	if (!acl && errno != ENOENT) // ENOENT: there is none
		return anaRefuse(path, "has an access list that can't be read");
	bool ok = true;
	acl_entry_t e; // macOS puts "everyone may not delete it" on some folders; only a permission counts here
	for (int i = ACL_FIRST_ENTRY; acl && ok && !acl_get_entry(acl, i, &e); i = ACL_NEXT_ENTRY) {
		acl_tag_t tag;
		ok = !acl_get_tag_type(e, &tag) && tag == ACL_EXTENDED_DENY;
	}
	if (acl)
		acl_free(acl);
	return ok || anaRefuse(path, "has an access list that lets others in");
}

// the file and every folder above it: whoever may write one of them could put another file there. No symbolic links.
static inline bool anaOnlyRootWrites(const char *path)
{
	char p[PATH_MAX];
	if (path[0] != '/' || strlen(path) >= sizeof p || !anaOnlyRootWritesOne("/"))
		return false;
	strcpy(p, path);
	for (char *s = strchr(p + 1, '/'); s; s = strchr(s + 1, '/')) {
		*s = 0;
		bool ok = anaOnlyRootWritesOne(p);
		*s = '/';
		if (!ok)
			return false;
	}
	return anaOnlyRootWritesOne(p);
}

// Not on a volume mounted over the folder: what root owns on a disk image is whatever its maker wrote there.
static inline bool anaOnRootsVolume(const char *path)
{
	struct stat st, root;
	return (!stat(path, &st) && !stat("/", &root) && st.st_dev == root.st_dev) || anaRefuse(path, "is on another volume than macOS");
}

// Is this a program that its own user must not steer from outside? The question dyld asks before it listens to DYLD_
// variables: a part of macOS, the hardened runtime, library validation. Everything else could be given foreign code anyway
// and keeps the variables for testing.
static inline bool anaProtected(void)
{
	uint32_t f = 0;
	const uint32_t strict = 0x10 /* forced library validation */ | 0x800 /* restrict */ | 0x2000 /* library validation */ |
	                        0x10000 /* hardened runtime */ | 0x4000000 /* platform binary */;
	if (issetugid() || csops(getpid(), 0 /* CS_OPS_STATUS */, &f, sizeof f) || (f & strict))
		return true;
	char p[PROC_PIDPATHINFO_MAXSIZE]; // the kernel's word: the path in the process is what its starter wrote, and links in it can be changed later
	return proc_pidpath(getpid(), p, sizeof p) <= 0 || !strncmp(p, "/System/", 8) || (!strncmp(p, "/usr/", 5) && strncmp(p, "/usr/local/", 11));
}

// The drivers and the layer read variables that change what they compile, load and write to files. In a protected
// program they count for nothing. Mesa's disk cache of compiled shaders lies in the home folder and is trusted unchecked, so
// root's programs do without it too: sudo keeps the user's HOME (and drops the user's variables).
static inline void anaCloseEnvironment(void)
{
	if (geteuid() == 0)
		setenv("MESA_SHADER_CACHE_DISABLE", "true", 1);
	if (!anaProtected())
		return;
	// (Khronos' VK_ variables stay: no driver reads them, and a program that brings a Vulkan of its own may have set them itself)
	static const char *const prefixes[] = {"MESA_", "GALLIVM_", "GALLIUM_", "LP_", "LVP_", "VN_", "VTEST_", "NVK_", "NAK_", "NV50_", "NOUVEAU_", "ANV_",
	                                       "INTEL_", "ISL_", "JAY_", "HASVK_", "NIR_", "TGSI_", "DRAW_", "LIBGL_", "ZINK_", "SVGA_", "ANASVGA_", "JIT_SYMBOL_MAP_DIR", "PERF_BUILDID_DIR", "LLVM_",
	                                       "ANATHEMA_METAL_"};
	char **e = *_NSGetEnviron();
	while (e && *e) {
		const char *eq = strchr(*e, '=');
		bool ours = false;
		for (size_t i = 0; eq && i < sizeof prefixes / sizeof *prefixes; i++)
			ours |= !strncmp(*e, prefixes[i], strlen(prefixes[i]));
		char name[256];
		if (ours && (size_t)(eq - *e) < sizeof name) {
			memcpy(name, *e, (size_t)(eq - *e));
			name[eq - *e] = 0;
			if (!unsetenv(name)) {
				e = *_NSGetEnviron(); // the list has moved up
				continue;
			}
		}
		e++;
	}
	setenv("MESA_SHADER_CACHE_DISABLE", "true", 1);
}

static inline int anaByName(const void *a, const void *b) { return strcmp((const char *)a, (const char *)b); }

// the drivers installed, by name; lavapipe (the processor) last, and only when asked for
static inline int anaDrivers(char out[ANA_MAX_DRIVERS][PATH_MAX], bool processor)
{
	int n = 0;
	DIR *d = anaOnlyRootWrites(ANA_DRIVER_DIR) && anaOnRootsVolume(ANA_DRIVER_DIR) ? opendir(ANA_DRIVER_DIR) : NULL;
	if (!d && !anaRefused[0]) // a sandbox that lets a program see the folder, but not look into it, must not look like "no card"
		snprintf(anaRefused, sizeof anaRefused, "%s can't be read: %s", ANA_DRIVER_DIR, strerror(errno));
	for (struct dirent *e; d && (e = readdir(d)) && n < ANA_MAX_DRIVERS - 1;) {
		size_t l = strlen(e->d_name);
		// libvulkan_NAME.dylib is a driver; libvulkan.1.dylib is Khronos' loader
		if (l < 17 || strncmp(e->d_name, "libvulkan_", 10) || strcmp(e->d_name + l - 6, ".dylib") || !strcmp(e->d_name, "libvulkan_lvp.dylib"))
			continue;
		snprintf(out[n], PATH_MAX, "%s/%s", ANA_DRIVER_DIR, e->d_name);
		n += anaOnlyRootWrites(out[n]) && anaOnRootsVolume(out[n]);
	}
	if (d)
		closedir(d);
	qsort(out, (size_t)n, PATH_MAX, anaByName);
	if (processor) {
		snprintf(out[n], PATH_MAX, "%s/libvulkan_lvp.dylib", ANA_DRIVER_DIR);
		if (!n || !access(out[n], F_OK)) // beside a card's driver it need not be installed: nothing to report
			n += anaOnlyRootWrites(out[n]) && anaOnRootsVolume(out[n]);
	}
	return n;
}

// a driver's own way in, without a loader between
// *dropped: our VMware driver's count of commands it left out because the card was full (absent in every other driver)
static inline PFN_vkGetInstanceProcAddr anaOpenDriver(const char *path, uint32_t (**dropped)(void))
{
	void *h = dlopen(path, RTLD_NOW | RTLD_LOCAL);
	if (!h)
		return NULL;
	PFN_vkNegotiateLoaderICDInterfaceVersion hello = (PFN_vkNegotiateLoaderICDInterfaceVersion)dlsym(h, "vk_icdNegotiateLoaderICDInterfaceVersion");
	uint32_t v = CURRENT_LOADER_ICD_INTERFACE_VERSION;
	if (hello && hello(&v) != VK_SUCCESS)
		return NULL;
	if (dropped)
		*dropped = (uint32_t (*)(void))dlsym(h, "vk_icdAnathemaDropped");
	return (PFN_vkGetInstanceProcAddr)dlsym(h, "vk_icdGetInstanceProcAddr");
}

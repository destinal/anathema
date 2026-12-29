# fwd.py PROGRAM.o... > fwd.c : every vk* function the objects ask for, passed on to the driver named by ANASVGA_DRIVER; no Vulkan loader needed. SPDX-License-Identifier: MIT
import subprocess, sys
names = sorted({w[1:] for l in subprocess.run(["llvm-nm", "-u", *sys.argv[1:]], capture_output=True, text=True, check=True).stdout.splitlines()
                for w in l.split() if w.startswith("_vk")} - {"vkCreateInstance"})
print('''#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <vulkan/vulkan.h>
''' + "".join(f'''__attribute__((used)) static void *p_{n};
__attribute__((naked)) void {n}_(void) __asm__("_{n}"); __attribute__((naked)) void {n}_(void) {{ __asm__("jmpq *_p_{n}(%rip)"); }}
''' for n in names) + '''VkResult vkCreateInstance(const VkInstanceCreateInfo *i, const VkAllocationCallbacks *a, VkInstance *o)
{
   const char *f = getenv("ANASVGA_DRIVER");
   void *h = dlopen(f ? f : "/tmp/libvulkan_lvp.dylib", RTLD_NOW | RTLD_LOCAL);
   if (!h) { fprintf(stderr, "%s\\n", dlerror()); exit(3); }
   PFN_vkGetInstanceProcAddr g = (PFN_vkGetInstanceProcAddr)dlsym(h, "vk_icdGetInstanceProcAddr");
   VkResult r = ((PFN_vkCreateInstance)g(NULL, "vkCreateInstance"))(i, a, o);
   if (r) return r;
''' + "".join(f'   if (!(p_{n} = (void *)g(*o, "{n}"))) {{ fprintf(stderr, "driver has no {n}\\n"); exit(3); }}\n' for n in names) + "   return r;\n}")

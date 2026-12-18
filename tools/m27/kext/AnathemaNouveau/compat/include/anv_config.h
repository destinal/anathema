/* SPDX-License-Identifier: MIT */
/* The kernel configuration nvkm is built with (forced in with -include). Only what nvkm tests is set. */
#ifndef ANV_CONFIG_H
#define ANV_CONFIG_H
#define __KERNEL__ 1
#define CONFIG_X86 1
#define CONFIG_X86_64 1
#define CONFIG_64BIT 1
#define CONFIG_PCI 1
/* the highest nvkm log level compiled in; the run-time level comes from the debug option string */
#define CONFIG_NOUVEAU_DEBUG 7
#define CONFIG_NOUVEAU_DEBUG_DEFAULT 3
/* nvkm's own I2C bit-banging, not Linux's i2c-algo-bit */
#define CONFIG_NOUVEAU_I2C_INTERNAL 1
#define CONFIG_NOUVEAU_I2C_INTERNAL_DEFAULT 1
/* left unset on purpose: CONFIG_ACPI, CONFIG_AGP, CONFIG_IOMMU_API, CONFIG_ARCH_TEGRA*, CONFIG_OF,
 * CONFIG_NOUVEAU_PLATFORM_DRIVER, CONFIG_DEBUG_FS, CONFIG_NOUVEAU_DEBUG_MMU, CONFIG_NOUVEAU_DEBUG_PUSH */
#endif

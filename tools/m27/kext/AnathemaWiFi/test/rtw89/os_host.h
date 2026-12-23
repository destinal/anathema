/* os_host.h: SPDX-License-Identifier: BSD-3-Clause */
#include <stddef.h>
#include <stdint.h>
extern size_t host_mem; extern int host_quiet; extern uint8_t host_cfg[4096]; extern const char *host_fw_dir;
void host_threads(void);

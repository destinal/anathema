// firmware.h: the firmware embedded in the kext (tools/embed-firmware.sh) and its lookup by nvkm's path.
// SPDX-License-Identifier: MIT
#pragma once
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif

struct anv_fw_file {
    const char *name;           // nvkm's path, e.g. "nvidia/gm204/gr/fecs_sig.bin"
    const unsigned char *data;
    uint32_t size;
    uint8_t sha256[32];
};
extern const struct anv_fw_file anv_fw_files[];    // ends with a NULL name
extern const char anv_fw_source[];                  // where the files came from ("linux-firmware <commit> ...")

// The file nvkm asked for, after checking its SHA-256 against the table's. NULL when the kext has no such file or
// its bytes do not check.
const void *anv_fw_find(const struct anv_fw_file *table, const char *name, uint64_t *size);
// how many files the table has, and their bytes
uint32_t anv_fw_count(const struct anv_fw_file *table, uint64_t *bytes);
void anv_fw_sha256(const uint8_t *data, uint64_t len, uint8_t out[32]);

#ifdef __cplusplus
}
#endif

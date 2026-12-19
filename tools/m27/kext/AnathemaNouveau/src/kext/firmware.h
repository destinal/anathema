// firmware.h: NVIDIA's GM20x firmware for nvkm's gr and acr, by nvkm's path: the pinned table (names, sizes, SHA-256,
// generated from tools/firmware.list), the files a local build embedded (tools/embed-firmware.sh; none in builds we
// distribute) and the runtime path the installer fills (ANV_FW_ROOT), all served through one store (firmware.c).
// SPDX-License-Identifier: MIT
#pragma once
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif

// Where the installer puts the files (tools/install-firmware.sh): ANV_FW_ROOT/<nvkm path>, e.g.
// /private/var/db/anathema-nouveau/firmware/nvidia/gm204/gr/fecs_inst.bin, every name an ordinary file (names
// linux-firmware keeps as links are copies), and LICENCE.nvidia next to nvidia/. Everything from ANV_FW_BASE down
// must be owned by root and not writable by group or others, and nothing on the way may be a symbolic link.
#define ANV_FW_BASE "/private/var/db/anathema-nouveau"
#define ANV_FW_ROOT ANV_FW_BASE "/firmware"

struct anv_fw_pin {
    const char *name;           // nvkm's path, e.g. "nvidia/gm204/gr/fecs_sig.bin"
    uint32_t size;
    uint8_t sha256[32];
};
extern const struct anv_fw_pin anv_fw_pins[];      // tools/gen-fwpins.sh; ends with a NULL name
extern const char anv_fw_source[];                  // "linux-firmware <commit> (tag <tag>)"

struct anv_fw_file {
    const char *name;
    const unsigned char *data;
    uint32_t size;
};
extern const struct anv_fw_file anv_fw_files[];    // tools/embed-firmware.sh; ends with a NULL name; empty in builds
                                                    // made with ANV_NO_FIRMWARE=1

void anv_fw_sha256(const uint8_t *data, uint64_t len, uint8_t out[32]);
const struct anv_fw_pin *anv_fw_pin_find(const struct anv_fw_pin *pins, const char *name);
// how many files the embedded table has, and their bytes
uint32_t anv_fw_count(const struct anv_fw_file *table, uint64_t *bytes);

// ---- reading the runtime path: the kernel's vnode calls (fwfile.cpp) or libc (the host tests) ----------------------
enum { ANV_FW_REG = 1, ANV_FW_DIR = 2, ANV_FW_OTHER = 3 };
#define ANV_FW_ENOENT 2         // the same on Darwin and Linux
struct anv_fw_stat {
    uint32_t uid;
    uint32_t mode;              // permission bits
    uint64_t size;
    int type;                   // ANV_FW_*: a symbolic link is ANV_FW_OTHER (never followed)
};
struct anv_fw_ops {
    // the path itself, without following a link in its last component; 0 or an errno
    int (*stat)(void *ctx, const char *path, struct anv_fw_stat *st);
    // opens for reading without following a link in the last component, and describes the opened file
    int (*open)(void *ctx, const char *path, void **file, struct anv_fw_stat *st);
    // reads up to len bytes from offset 0; *got: how many it read
    int (*read)(void *ctx, void *file, void *buf, uint64_t len, uint64_t *got);
    void (*close)(void *ctx, void *file);
    void *ctx;
};
extern const struct anv_fw_ops anv_fw_kernel_ops;  // the kernel's vnode calls (fwfile.cpp)

// ---- the store: what mk_firmware_get serves ------------------------------------------------------------------------
// A chip's set (every pinned name under nvidia/<chip>/) is loaded whole on the first request for one of its names, on
// the caller's thread (it must be able to block: nvkm's constructors on the start thread, after the Data volume
// wait), and only once: the embedded copy of a file if the kext has one that checks, else the file under base. If any
// file of the set is missing or refused, none is served (nvkm then builds no gr and acr has nothing to boot: the
// display works, 3D and compute are absent), one line says which file and where it belongs, and it is not tried
// again for the store's life. Calls are serialised by the caller (the kext: nvkm's constructors, on the start thread).
#define ANV_FW_MAX 64
#define ANV_FW_CHIPS 4
enum { ANV_FW_UNTRIED = 0, ANV_FW_LOADED = 1, ANV_FW_ABSENT = -1 };
struct anv_fw_store {
    const struct anv_fw_pin *pins;
    const struct anv_fw_file *embedded;
    const struct anv_fw_ops *ops;       // NULL: no runtime path (only what the kext embeds)
    const char *base;                   // ANV_FW_BASE; the files are under base/firmware
    uint32_t owner;                     // the uid every directory and file from base down must have (0)
    const void *data[ANV_FW_MAX];       // by pin index, while the chip's set is loaded
    uint8_t owned[ANV_FW_MAX];          // 1: a copy read from the runtime path (mk_alloc'd, size of the pin)
    struct { char chip[8]; int state; uint32_t embedded, runtime; } chip[ANV_FW_CHIPS];
    char status[240];                   // the last set's outcome, for the registry and the logs
};
void anv_fw_store_init(struct anv_fw_store *s, const struct anv_fw_pin *pins, const struct anv_fw_file *embedded,
                       const struct anv_fw_ops *ops, const char *base, uint32_t owner);
// the file nvkm asked for (NULL: not pinned, or its chip's set is not complete); stays valid until anv_fw_store_free
const void *anv_fw_get(struct anv_fw_store *s, const char *name, uint64_t *size);
// loads a chip's set now ("gm204"); returns its state (ANV_FW_LOADED or ANV_FW_ABSENT)
int anv_fw_load_chip(struct anv_fw_store *s, const char *chip);
// frees what was read from the runtime path; every pointer anv_fw_get handed out is then invalid
void anv_fw_store_free(struct anv_fw_store *s);

#ifdef __cplusplus
}
#endif

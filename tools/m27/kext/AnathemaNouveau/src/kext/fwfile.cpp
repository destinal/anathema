// fwfile.cpp: the kernel's side of firmware.c's runtime path (anv_fw_ops): lookups and reads with the BSD vnode KPIs,
// as persist.cpp does its record file. Only called on a thread that can block (the GPU start thread, after
// persist_open's bounded wait for the Data volume). No call follows a symbolic link in the last component of its path:
// firmware.c checks every directory from the base down itself, so no link anywhere on the way is followed.
// SPDX-License-Identifier: MIT
#include <IOKit/IOLib.h>
#include <sys/vnode.h>
#include <sys/fcntl.h>
#include <sys/uio.h>
#include <sys/errno.h>
#include "../os/mk.h"
#include "firmware.h"

static int describe(vnode_t vp, vfs_context_t ctx, anv_fw_stat *st)
{
    struct vnode_attr va;
    VATTR_INIT(&va);
    VATTR_WANTED(&va, va_uid);
    VATTR_WANTED(&va, va_mode);
    VATTR_WANTED(&va, va_data_size);
    int e = vnode_getattr(vp, &va, ctx);
    if (e) return e;
    if (!VATTR_IS_SUPPORTED(&va, va_uid) || !VATTR_IS_SUPPORTED(&va, va_mode)) return ENOTSUP;
    enum vtype t = vnode_vtype(vp);
    st->type = t == VREG ? ANV_FW_REG : t == VDIR ? ANV_FW_DIR : ANV_FW_OTHER;
    st->uid = va.va_uid;
    st->mode = va.va_mode & 07777;
    st->size = VATTR_IS_SUPPORTED(&va, va_data_size) ? va.va_data_size : 0;
    return 0;
}

static int fw_stat(void *, const char *path, anv_fw_stat *st)
{
    vfs_context_t ctx = vfs_context_create(nullptr);
    if (!ctx) return ENOMEM;
    vnode_t vp = nullptr;
    int e = vnode_lookup(path, VNODE_LOOKUP_NOFOLLOW, &vp, ctx);
    if (!e) {
        e = describe(vp, ctx, st);
        vnode_put(vp);
    }
    vfs_context_rele(ctx);
    return e;
}

struct FwFile { vnode_t vp; vfs_context_t ctx; };

static int fw_open(void *, const char *path, void **file, anv_fw_stat *st)
{
    FwFile *f = (FwFile *)IOMallocZero(sizeof(FwFile));
    if (!f) return ENOMEM;
    if (!(f->ctx = vfs_context_create(nullptr))) { IOFree(f, sizeof(*f)); return ENOMEM; }
    // O_NOFOLLOW and VNODE_LOOKUP_NOFOLLOW: a link in the last component fails to open (ELOOP) instead of being read
    int e = vnode_open(path, FREAD | O_NOFOLLOW, 0, VNODE_LOOKUP_NOFOLLOW, &f->vp, f->ctx);
    if (!e && (e = describe(f->vp, f->ctx, st))) vnode_close(f->vp, FREAD, f->ctx);
    if (e) {
        vfs_context_rele(f->ctx);
        IOFree(f, sizeof(*f));
        return e;
    }
    *file = f;
    return 0;
}

static int fw_read(void *, void *file, void *buf, uint64_t len, uint64_t *got)
{
    FwFile *f = (FwFile *)file;
    *got = 0;
    uio_t u = uio_create(1, 0, UIO_SYSSPACE, UIO_READ);
    if (!u) return ENOMEM;
    uio_addiov(u, CAST_USER_ADDR_T(buf), len);
    int e = VNOP_READ(f->vp, u, 0, f->ctx);
    *got = len - (uint64_t)uio_resid(u);
    uio_free(u);
    return e;
}

static void fw_close(void *, void *file)
{
    FwFile *f = (FwFile *)file;
    vnode_close(f->vp, FREAD, f->ctx);
    vfs_context_rele(f->ctx);
    IOFree(f, sizeof(*f));
}

const anv_fw_ops anv_fw_kernel_ops = { fw_stat, fw_open, fw_read, fw_close, nullptr };

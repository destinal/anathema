/* AnathemaSandbox: the file hooks beyond open, create, unlink, rename, exec and truncate. Part of sandbox.c. What each
 * asks was compared with 27.3 from outside, one rule at a time (README.md has the table). */
#include <sys/attr.h>
/* stat, lstat, fstatat. fstat of an open file is not asked, there either */
static int anx_v_stat(kauth_cred_t cred, kauth_cred_t file, struct vnode *vp, void *label) {
    if (!anx_eval_on) return anx_h_vnode_check_stat((uint64_t)cred, (uint64_t)file, (uint64_t)vp, (uint64_t)label, 0, 0);
    return anx_file1(ANX_OP_FILE_READ_METADATA, vp);
}
/* readlink, and every lookup that follows the link */
static int anx_v_readlink(kauth_cred_t cred, struct vnode *vp, void *label) {
    return anx_eval_on ? anx_file1(ANX_OP_FILE_READ_METADATA, vp) : 0;
}
static int anx_v_getattrlist(kauth_cred_t cred, struct vnode *vp, void *label, struct attrlist *al) {
    if (!anx_eval_on) return anx_h_vnode_check_getattrlist((uint64_t)cred, (uint64_t)vp, (uint64_t)label, (uint64_t)al, 0, 0);
    return anx_file1(ANX_OP_FILE_READ_METADATA, vp);
}
/* access(2) with R_OK, W_OK, X_OK, and the "user access" attribute, one bit at a time. X_OK on a directory is a search,
 * which no operation is about; F_OK and the extended bits (1 << 9 and up) are not asked about on 27.3 either. */
static int anx_v_access(kauth_cred_t cred, struct vnode *vp, void *label, int mode) {
    if (!anx_eval_on) return anx_h_vnode_check_access((uint64_t)cred, (uint64_t)vp, (uint64_t)label, (uint64_t)mode, 0, 0);
    int ops[3], n = 0;
    if (!vp) return 0;
    if (mode & VREAD) ops[n++] = ANX_OP_FILE_READ_DATA; /* the kernel hands over R_OK << 6 and so on (mac_vfs.c) */
    if (mode & VWRITE) ops[n++] = ANX_OP_FILE_WRITE_DATA;
    if ((mode & VEXEC) && vnode_vtype(vp) != VDIR) ops[n++] = ANX_OP_PROCESS_EXEC;
    return n ? anx_file(ops, n, vp, 0, 0, 0) : 0;
}
static int anx_v_getxattr(kauth_cred_t cred, struct vnode *vp, void *label, const char *name, void *uio) {
    if (!anx_eval_on) return anx_h_vnode_check_getextattr((uint64_t)cred, (uint64_t)vp, (uint64_t)label, (uint64_t)name, (uint64_t)uio, 0);
    static const int ops[] = { ANX_OP_FILE_READ_XATTR };
    return anx_file_x(ops, 1, vp, 0, 0, 0, name);
}
static int anx_v_listxattr(kauth_cred_t cred, struct vnode *vp, void *label) {
    if (!anx_eval_on) return anx_h_vnode_check_listextattr((uint64_t)cred, (uint64_t)vp, (uint64_t)label, 0, 0, 0);
    return anx_file1(ANX_OP_FILE_READ_METADATA, vp);
}
static int anx_v_setxattr(kauth_cred_t cred, struct vnode *vp, void *label, const char *name, void *uio) {
    if (!anx_eval_on) return anx_h_vnode_check_setextattr((uint64_t)cred, (uint64_t)vp, (uint64_t)label, (uint64_t)name, (uint64_t)uio, 0);
    static const int ops[] = { ANX_OP_FILE_WRITE_XATTR };
    return anx_file_x(ops, 1, vp, 0, 0, 0, name);
}
static int anx_v_rmxattr(kauth_cred_t cred, struct vnode *vp, void *label, const char *name) {
    if (!anx_eval_on) return anx_h_vnode_check_deleteextattr((uint64_t)cred, (uint64_t)vp, (uint64_t)label, (uint64_t)name, 0, 0);
    static const int ops[] = { ANX_OP_FILE_WRITE_XATTR };
    return anx_file_x(ops, 1, vp, 0, 0, 0, name);
}
static int anx_v_chmod(kauth_cred_t cred, struct vnode *vp, void *label, int mode) {
    if (!anx_eval_on) return anx_h_vnode_check_setmode((uint64_t)cred, (uint64_t)vp, (uint64_t)label, (uint64_t)mode, 0, 0);
    return anx_file1(ANX_OP_FILE_WRITE_MODE, vp);
}
static int anx_v_chflags(kauth_cred_t cred, struct vnode *vp, void *label, unsigned long flags) {
    if (!anx_eval_on) return anx_h_vnode_check_setflags((uint64_t)cred, (uint64_t)vp, (uint64_t)label, (uint64_t)flags, 0, 0);
    return anx_file1(ANX_OP_FILE_WRITE_FLAGS, vp);
}
static int anx_v_utimes(kauth_cred_t cred, struct vnode *vp, void *label) {
    if (!anx_eval_on) return anx_h_vnode_check_setutimes((uint64_t)cred, (uint64_t)vp, (uint64_t)label, 0, 0, 0);
    return anx_file1(ANX_OP_FILE_WRITE_TIMES, vp);
}
static int anx_v_chown(kauth_cred_t cred, struct vnode *vp, void *label) {
    if (!anx_eval_on) return anx_h_vnode_check_setowner((uint64_t)cred, (uint64_t)vp, (uint64_t)label, 0, 0, 0);
    return anx_file1(ANX_OP_FILE_WRITE_OWNER, vp);
}
static int anx_v_setacl(kauth_cred_t cred, struct vnode *vp, void *label) {
    if (!anx_eval_on) return anx_h_vnode_check_setacl((uint64_t)cred, (uint64_t)vp, (uint64_t)label, 0, 0, 0);
    return anx_file1(ANX_OP_FILE_WRITE_ACL, vp);
}
/* setattrlist: Finder info has its own operation, every other attribute (times, mode, owner too) is file-write*; the
 * kernel asks the flags hook as well when flags are among them */
static int anx_v_setattrlist(kauth_cred_t cred, struct vnode *vp, void *label, struct attrlist *al) {
    if (!anx_eval_on) return anx_h_vnode_check_setattrlist((uint64_t)cred, (uint64_t)vp, (uint64_t)label, (uint64_t)al, 0, 0);
    int ops[2], n = 0;
    if (!al || !vp) return 0;
    if (al->commonattr & ATTR_CMN_FNDRINFO) ops[n++] = ANX_OP_FILE_WRITE_FINDERINFO;
    if ((al->commonattr & ~ATTR_CMN_FNDRINFO) | al->volattr | al->dirattr | al->fileattr | al->forkattr) ops[n++] = ANX_OP_FILE_WRITE;
    return n ? anx_file(ops, n, vp, 0, 0, 0) : 0;
}

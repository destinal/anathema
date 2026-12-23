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

/* AnathemaSandbox: executable memory. Part of sandbox.c. */
struct fileglob;
extern struct vnode *fg_get_vnode(struct fileglob *fg);
/* mmap of a file with PROT_EXEC. A mapping made without it may still be made executable later: 27.3 does not ask then */
static int anx_f_mmap(kauth_cred_t cred, struct fileglob *fg, void *label, int prot, int flags, uint64_t pos, int *maxprot) {
    if (!anx_eval_on) return anx_h_file_check_mmap((uint64_t)cred, (uint64_t)fg, (uint64_t)label, (uint64_t)prot, (uint64_t)flags, pos);
    static const int ops[] = { ANX_OP_FILE_MAP_EXECUTABLE };
    struct vnode *vp = (prot & VM_PROT_EXECUTE) && fg ? fg_get_vnode(fg) : 0;
    return vp ? anx_file(ops, 1, vp, 0, 0, 0) : 0;
}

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
/* mmap with MAP_JIT, whatever its protection; the caller gets EINVAL for a no (kern_mman.c). At every exec the kernel
 * also asks, with no address and no maxprot, whether the new program could: the answer only picks the size of its address
 * space, so a no there refuses nothing and is not reported. */
#define ANX_MAP_JIT 0x800
static int anx_p_map_anon(struct proc *p, kauth_cred_t cred, user_addr_t at, user_size_t size, int prot, int flags, int *maxprot) {
    if (!anx_eval_on) return anx_h_proc_check_map_anon((uint64_t)p, (uint64_t)cred, at, size, (uint64_t)prot, (uint64_t)flags);
    static const int op = ANX_OP_DYNAMIC_CODE;
    if (!(flags & ANX_MAP_JIT) || !maxprot) return 0;
    struct anx_ctr *c;
    struct anx_prof *f = anx_prof_get_for(p, &c, &op, 1);
    if (!f) return 0;
    uint64_t t0 = mach_absolute_time();
    char who[20];
    struct anx_sbq q = { 0 };
    q.op = op;
    proc_name(proc_pid(p), who, sizeof who);
    int e = anx_decide(p, who, f, c, &q, "MAP_JIT", 0, 0, 0, 0);
    anx_prof_put(f, c);
    anx_opc_add(op, ns, mach_absolute_time() - t0);
    return e;
}

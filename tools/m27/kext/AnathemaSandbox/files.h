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
/* A second name (link) or a copy (clone) must not open what the first name keeps shut: 27.3 refuses it when the profile
 * says no to one of these operations for the source and yes for the new name. The sets were found by trying every
 * file, process and snapshot operation in turn; file-write-unlink, -setugid and the mount operations are not in it. */
static const int anx_widen_link[] = { 14, 15, 16, 17, 18, 19, 20, 21, 22, 26, 27, 28, 29, 30, 32, 35, 36, 37, 38, 39, 40, 41, 43, 45,
                                      58, 59, 60, 61, 125, 126, 203 };
static const int anx_widen_clone[] = { ANX_OP_FILE_READ_DATA, ANX_OP_FILE_READ_METADATA, ANX_OP_FILE_READ_XATTR };
static int anx_widens(const int *ops, int nops, struct vnode *vp, struct vnode *dvp, struct componentname *cnp) {
    struct proc *p = current_proc();
    struct anx_ctr *c;
    struct anx_prof *f = anx_prof_get_for(p, &c, ops, nops);
    if (!f) return 0;
    int e = 0;
    char *buf = IOMallocZeroData_external(2 * (ANX_PATH_MAX + ANX_DPATH_MAX)), who[20];
    char *to = buf ? buf + ANX_PATH_MAX + ANX_DPATH_MAX : 0;
    int n = buf ? anx_path_of(vp, buf, 0, 0) : -1, m = buf ? anx_path_of(dvp, to, cnp->cn_nameptr, cnp->cn_namelen) : -1;
    struct anx_sbq a = { 0 }, b;
    a.file = 1, a.vtype = anx_vtype(vp);
    b = a;
    if (n >= 0 && m >= 0) { /* no path: the questions before this one were refused for it when they needed it */
        a.plen = anx_fold(buf, (uint32_t)n, buf + ANX_PATH_MAX), a.path = buf + ANX_PATH_MAX;
        b.plen = anx_fold(to, (uint32_t)m, to + ANX_PATH_MAX), b.path = to + ANX_PATH_MAX;
        for (int k = 0; k < nops && !e; k++) {
            struct anx_sbr r, s;
            if (anx_prof_always(f, ops + k, 1)) continue;
            a.op = b.op = ops[k];
            if (!anx_answer(p, f, c, &a, &r, vp, 0, 0) || anx_answer(p, f, c, &b, &s, dvp, 1, 0)) continue;
            proc_selfname(who, sizeof who);
            int enf = anx_enforcing(who);
            anx_opc_add(ops[k], no, 1);
            anx_report(who, proc_pid(p), ops[k], a.path, &r, enf, "a link or clone that would allow it");
            e = enf ? r.err : 0;
        }
    }
    if (buf) IOFreeData(buf, 2 * (ANX_PATH_MAX + ANX_DPATH_MAX));
    anx_prof_put(f, c);
    return e;
}
#define ANX_N(a) (int)(sizeof(a) / sizeof(a)[0])
static int anx_v_link(kauth_cred_t cred, struct vnode *dvp, void *dlabel, struct vnode *vp, void *label, struct componentname *cnp) {
    if (!anx_eval_on) return anx_h_vnode_check_link((uint64_t)cred, (uint64_t)dvp, (uint64_t)dlabel, (uint64_t)vp, (uint64_t)label, (uint64_t)cnp);
    static const int to[] = { ANX_OP_FILE_LINK, ANX_OP_FILE_WRITE_CREATE };
    int e = anx_file1(ANX_OP_FILE_LINK, vp);
    if (!e && cnp) e = anx_file(to, 2, dvp, cnp->cn_nameptr, cnp->cn_namelen, anx_vtype(vp));
    return e || !cnp ? e : anx_widens(anx_widen_link, ANX_N(anx_widen_link), vp, dvp, cnp);
}
static int anx_v_clone(kauth_cred_t cred, struct vnode *dvp, void *dlabel, struct vnode *vp, void *label, struct componentname *cnp) {
    if (!anx_eval_on) return anx_h_vnode_check_clone((uint64_t)cred, (uint64_t)dvp, (uint64_t)dlabel, (uint64_t)vp, (uint64_t)label, (uint64_t)cnp);
    static const int from[] = { ANX_OP_FILE_CLONE, ANX_OP_FILE_READ_DATA }, to[] = { ANX_OP_FILE_WRITE_CREATE };
    int e = anx_file(from, 2, vp, 0, 0, 0);
    if (!e && cnp) e = anx_file(to, 1, dvp, cnp->cn_nameptr, cnp->cn_namelen, anx_vtype(vp));
    return e || !cnp ? e : anx_widens(anx_widen_clone, ANX_N(anx_widen_clone), vp, dvp, cnp);
}
/* renamex_np RENAME_SWAP: both names go away and both are made anew */
static int anx_v_swap(kauth_cred_t cred, struct vnode *a, void *la, struct vnode *b, void *lb) {
    if (!anx_eval_on) return anx_h_vnode_check_swap((uint64_t)cred, (uint64_t)a, (uint64_t)la, (uint64_t)b, (uint64_t)lb, 0);
    static const int ops[] = { ANX_OP_FILE_WRITE_UNLINK, ANX_OP_FILE_WRITE_CREATE };
    int e = anx_file(ops, 2, a, 0, 0, 0);
    return e ? e : anx_file(ops, 2, b, 0, 0, 0);
}
/* flock, fcntl locks, O_SHLOCK. Asking whether there is a lock (F_GETLK) is no lock */
static int anx_f_lock(kauth_cred_t cred, struct fileglob *fg, void *label, int op, void *fl) {
    if (!anx_eval_on) return anx_h_file_check_lock((uint64_t)cred, (uint64_t)fg, (uint64_t)label, (uint64_t)op, (uint64_t)fl, 0);
    return op == 7 /* F_GETLK */ || op == 92 /* F_OFD_GETLK */ || !fg ? 0 : anx_file1(ANX_OP_FILE_LOCK, fg_get_vnode(fg));
}
/* Every path lookup, before it, and again after each symlink: is there such a file? The subject is the path as the
 * caller gave it, made absolute and simplified as text (27.3: "/tmp/x", not "/private/tmp/x"; "a/../b" is "b"), so no
 * vnode filter matches. The kernel hands over the rest of the path, NUL-terminated (vfs_lookup.c); its length argument
 * is not set yet the first time. */
static int anx_v_preflight(kauth_cred_t cred, struct vnode *dvp, void *dlabel, const char *path, size_t len) {
    if (!anx_eval_on) return anx_h_vnode_check_lookup_preflight((uint64_t)cred, (uint64_t)dvp, (uint64_t)dlabel, (uint64_t)path, (uint64_t)len, 0);
    static const int op = ANX_OP_FILE_TEST_EXISTENCE;
    struct proc *p = current_proc();
    struct anx_ctr *c;
    struct anx_prof *f = path && *path ? anx_prof_get_for(p, &c, &op, 1) : 0;
    if (!f) return 0;
    uint64_t t0 = mach_absolute_time();
    int e = 0, at = 0, dd = 0, n = -1;
    char *raw = IOMallocData_external(2 * ANX_PATH_MAX + ANX_DPATH_MAX), *simple = raw + ANX_PATH_MAX, who[20];
    struct anx_sbq q = { 0 };
    q.op = op, q.lookup = q.file = 1;
    if (raw && (*path == '/' || (at = anx_path_of(dvp, raw, 0, 0)) >= 0)) {
        if (*path != '/' && at < ANX_PATH_MAX - 1) raw[at++] = '/';
        while (*path && at < ANX_PATH_MAX) raw[at++] = *path++;
        if (at < ANX_PATH_MAX) raw[at] = 0, n = anx_path_simplify(raw, (uint32_t)at, simple, ANX_PATH_MAX, &dd);
    }
    if (n >= 0) q.path = simple + ANX_PATH_MAX, q.plen = anx_fold_as_is(simple, (uint32_t)n, simple + ANX_PATH_MAX);
    else q.path_err = raw ? ENOENT : ENOMEM, anx_inc(no_path);
    proc_selfname(who, sizeof who);
    e = anx_decide(p, who, f, c, &q, q.path ? q.path : "(no path)", 0, 0, 0, 0);
    if (n >= 0 && dd) /* and the directories it only passes through */
        for (uint32_t i = 0, l; !e && (l = anx_path_left(raw, (uint32_t)at, i, &i));) {
            if ((n = anx_path_simplify(raw, l, simple, ANX_PATH_MAX, &dd)) < 0) break;
            q.plen = anx_fold_as_is(simple, (uint32_t)n, simple + ANX_PATH_MAX);
            e = anx_decide(p, who, f, c, &q, q.path, 0, 0, 0, 0);
        }
    if (raw) IOFreeData(raw, 2 * ANX_PATH_MAX + ANX_DPATH_MAX);
    anx_prof_put(f, c);
    anx_opc_add(op, ns, mach_absolute_time() - t0);
    return e;
}

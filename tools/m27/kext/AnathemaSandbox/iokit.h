/* AnathemaSandbox: the IOKit hooks. Part of sandbox.c. A class filter matches the object's class and every one it
 * inherits from (27.3: (iokit-user-client-class "IOService") matches RootDomainUserClient). */
extern int anx_io_classes(void *o, const char **out, int max);
extern int anx_io_keys(void *o, int (*each)(void *, const char *), void *cx);
#define ANX_IO_CLASSES 16

struct anx_io {
    struct proc *p;
    struct anx_prof *f;
    struct anx_ctr *c;
    int op, n; /* n names */
    const char *who;
    struct anx_sbq q;
    struct anx_sbname names[ANX_IO_CLASSES + 1];
};
/* one question; prop: about that property too */
static int anx_io_ask(void *v, const char *prop) {
    struct anx_io *a = v;
    char subj[96];
    size_t at = anx_strlcpy(subj, a->n ? a->names[0].s : "?", sizeof subj);
    if (prop) {
        a->names[a->n] = (struct anx_sbname){ ANX_F_IOKIT_PROPERTY, prop };
        at = anx_cat(subj, sizeof subj, at, " ");
        anx_cat(subj, sizeof subj, at, prop);
    }
    a->q.more = a->names;
    a->q.nmore = a->n + (prop != 0);
    return anx_decide(a->p, a->who, a->f, a->c, &a->q, subj, 0, 0, 0, 0);
}
/* operation op of the current process on IOKit object o. type: the user client type asked for, -1 none. props: ask once
 * for each key of this dictionary */
static int anx_iokit(int op, void *o, int64_t type, const char *prop, void *props) {
    struct anx_io a = { current_proc() };
    char who[20];
    const char *cl[ANX_IO_CLASSES];
    if (!(a.f = anx_prof_get_for(a.p, &a.c, &op, 1))) return 0;
    uint64_t t0 = mach_absolute_time();
    a.n = anx_io_classes(o, cl, ANX_IO_CLASSES - 1);
    for (int i = 0; i < a.n; i++) a.names[i] = (struct anx_sbname){ ANX_F_IOKIT_CLASS, cl[i] };
    a.q.op = op;
    if (a.n) a.q.name = cl[0], a.q.name_id = ANX_F_IOKIT_CLASS, a.q.nlen = (uint32_t)strlen(cl[0]); /* what an extension names */
    if (a.n && op == ANX_OP_IOKIT_OPEN_USER_CLIENT) a.names[a.n] = (struct anx_sbname){ ANX_F_IOKIT_CONNECTION, cl[0] }, a.n++;
    if (type >= 0) a.q.num_id = ANX_F_IOKIT_CLIENT_TYPE, a.q.num = (uint64_t)type;
    proc_selfname(who, sizeof who);
    a.who = who;
    int e = props ? anx_io_keys(props, anx_io_ask, &a) : anx_io_ask(&a, prop);
    if (e < 0) e = anx_io_ask(&a, 0); /* properties that are no dictionary */
    anx_prof_put(a.f, a.c);
    anx_opc_add(op, ns, mach_absolute_time() - t0);
    return e;
}
/* the user client is made already: the kernel throws it away again */
static int anx_i_open(kauth_cred_t cred, void *client, unsigned int type) {
    if (!anx_eval_on) return anx_h_iokit_check_open((uint64_t)cred, (uint64_t)client, (uint64_t)type, 0, 0, 0);
    return anx_iokit(ANX_OP_IOKIT_OPEN_USER_CLIENT, client, -1, 0, 0);
}
static int anx_i_open_service(kauth_cred_t cred, void *service, unsigned int type) {
    if (!anx_eval_on) return anx_h_iokit_check_open_service((uint64_t)cred, (uint64_t)service, (uint64_t)type, 0, 0, 0);
    return anx_iokit(ANX_OP_IOKIT_OPEN_SERVICE, service, type, 0, 0);
}
static int anx_i_get(kauth_cred_t cred, void *entry, const char *name) {
    if (!anx_eval_on) return anx_h_iokit_check_get_property((uint64_t)cred, (uint64_t)entry, (uint64_t)name, 0, 0, 0);
    return anx_iokit(ANX_OP_IOKIT_GET_PROPERTIES, entry, -1, name, 0);
}
/* all properties at once: 1 = the kernel asks the hook above about each and leaves the refused ones out */
static int anx_i_filter(kauth_cred_t cred, void *entry) {
    if (!anx_eval_on) return anx_h_iokit_check_filter_properties((uint64_t)cred, (uint64_t)entry, 0, 0, 0, 0);
    static const int op = ANX_OP_IOKIT_GET_PROPERTIES;
    struct anx_ctr *c;
    struct anx_prof *f = anx_prof_get_for(current_proc(), &c, &op, 1);
    if (f) anx_prof_put(f, c);
    return f != 0;
}
static int anx_i_set(kauth_cred_t cred, void *entry, void *props) {
    if (!anx_eval_on) return anx_h_iokit_check_set_properties((uint64_t)cred, (uint64_t)entry, (uint64_t)props, 0, 0, 0);
    return anx_iokit(ANX_OP_IOKIT_SET_PROPERTIES, entry, -1, 0, props);
}

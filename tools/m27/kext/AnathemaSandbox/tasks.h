/* AnathemaSandbox: task ports of other processes. Part of sandbox.c. */

/* xnu's struct proc_ident (not in the exported headers): the unique id, a word with the pid, the pid version. Public
 * 12377 keeps four flags below the pid; the unique id says which reading is right. */
struct anx_pident {
    uint64_t uid;
    uint32_t pid;
    int ver;
};
static struct proc *anx_find_ident(const struct anx_pident *i) {
    for (int sh = 4; sh >= 0; sh -= 4) {
        struct proc *q = proc_find((int)(i->pid >> sh));
        if (q && proc_uniqueid(q) == i->uid) return q;
        if (q) proc_rele(q);
    }
    return 0;
}
/* what filter target needs to know about p */
static void anx_rel_of(struct proc *p, struct anx_rel *r) {
    r->uid = proc_uniqueid(p);
    r->pid = proc_pid(p);
    r->ppid = proc_ppid(p);
    r->pgid = proc_pgrpid(p);
    r->init = proc_isinitproc(p) != 0;
    lck_mtx_lock(anx_Pl);
    struct anx_proc *e = anx_proc_get(&anx_P, r->uid);
    r->box = e ? e->box : 0;
    lck_mtx_unlock(anx_Pl);
}

/* the current process wants a port of flavor f for task t (task_name_for_pid and its siblings; processor_set_tasks asks
 * for every task on the list, and leaves out those that are refused) */
static int anx_task_port(const struct anx_pident *t, int flavor) {
    struct proc *p = current_proc(), *o;
    int op = t ? anx_task_op(flavor, proc_uniqueid(p) == t->uid) : -1;
    if (op < 0) return 0;
    struct anx_ctr *c;
    struct anx_prof *f = anx_prof_get_for(p, &c, &op, 1);
    if (!f) return 0;
    uint64_t t0 = mach_absolute_time();
    struct anx_rel me, tr = { t->uid, 0, -1, -1, -1, 0 }; /* gone already: "others" */
    char tn[20] = "?", who[20];
    if ((o = anx_find_ident(t))) {
        anx_rel_of(o, &tr);
        proc_name(tr.pid, tn, sizeof tn);
        proc_rele(o); /* one process reference at a time (mac_policy.h) */
    }
    anx_rel_of(p, &me);
    proc_selfname(who, sizeof who);
    struct anx_sbq q = { 0 };
    q.op = op;
    q.target_rel = anx_target_rel(&me, &tr);
    int e = anx_decide(p, who, f, c, &q, tn, 0, 0, 0, 0);
    anx_prof_put(f, c);
    anx_opc_add(op, ns, mach_absolute_time() - t0);
    return e;
}
static int anx_p_task(kauth_cred_t cred, const struct anx_pident *t, int flavor) {
    if (!anx_eval_on) return anx_h_proc_check_get_task_with_flavor((uint64_t)cred, (uint64_t)t, (uint64_t)flavor, 0, 0, 0);
    return anx_task_port(t, flavor);
}
static int anx_p_expose(kauth_cred_t cred, const struct anx_pident *t, int flavor) {
    if (!anx_eval_on) return anx_h_proc_check_expose_task_with_flavor((uint64_t)cred, (uint64_t)t, (uint64_t)flavor, 0, 0, 0);
    return anx_task_port(t, flavor);
}

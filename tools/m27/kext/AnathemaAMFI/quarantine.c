/* AnathemaAMFI: the "Quarantine" MAC policy's audit token lookup, which libquarantine's responsibility calls need.
 *
 * No Quarantine policy runs on Anathema. xcp3 (tools/xcp/loadkexts.c) registers a stand-in of that name that shares
 * the sandbox stand-in's syscall, and that answers 0 to every call without writing anything. One of those calls
 * (182) asks for the audit token of a process; responsibility_get_responsible_audit_token_for_audit_token and
 * responsibility_get_attribution_for_audittoken make it, take the 0 for success and hand back whatever was in the
 * caller's buffer. tccd builds every request's attribution chain from that token: it logged
 * "proc_pidpath_audittoken() failed from PID[1918988898]" (four bytes of a path: "brar") and "Failed to create
 * attribution chain from message", and answered no request at all, so no app could get Accessibility, Input
 * Monitoring, Screen Recording or Automation, even with a TCC.db row. An error answer (tried: ENOPOLICY) is no
 * better: tccd fails the chain the same way.
 *
 * This registers the policy first (kexts start long before launchd, when xcp3's registration runs and now gets
 * EEXIST) with an ops table whose only hook is the policy syscall. Call 182 gets the kernel's own audit token of
 * the process named by its pid and pidversion, the token a mach message from that process carries, and only while
 * that process lives (ESRCH for a gone or reused pid). Every other call keeps the answer it had: 0, nothing written.
 *
 * Who is responsible for whom is not decided here: libquarantine asks with the pid it has, and with nothing that
 * tracks responsibility at spawn (the real Quarantine.kext does), tccd attributes each process to itself (seen:
 * an app extension is its own responsible process, not its app). RELAXES A SECURITY CHECK compared with before:
 * TCC requests, which all failed (denied), are decided by tccd again, from TCC.db and the user's answers.
 */
#include <mach/mach_types.h>
#include <sys/types.h>
#include <sys/errno.h>

struct proc;
extern int copyin(const user_addr_t uaddr, void *kaddr, size_t len);
extern int copyout(const void *kaddr, user_addr_t udaddr, size_t len);
extern struct proc *proc_find(int pid);
extern int proc_rele(struct proc *p);
extern task_t proc_task(struct proc *p);
extern kern_return_t task_info(task_t task, int flavor, void *out, unsigned int *count);
extern int printf(const char *, ...);

/* the same struct mac_policy_conf as policy.c's */
struct anx_policy_conf {
    const char *name, *fullname;
    const char *const *labelnames;
    unsigned int labelname_count;
    const void *ops;
    int loadtime_flags;
    int *field_off;
    int runtime_flags;
    void *list, *data;
};
extern int mac_policy_register(struct anx_policy_conf *conf, unsigned int *handle, void *xd);

#define QTN_SYSCALL_AUDIT_TOKEN 182
#define TASK_AUDIT_TOKEN 15 /* mach/task_info.h: the flavor, 8 words */

/* call 182's argument, as libquarantine (27.3) passes it: seen from the calls themselves, the pid and pidversion
 * of a live process in the first two words and the caller's audit_token_t (or NULL) in the third */
struct qtn_token_req {
    uint64_t pid, pidversion;
    user_addr_t token;
};

static int anx_qtn_syscall(struct proc *p, int call, user_addr_t arg) {
    struct qtn_token_req r;
    uint32_t t[8];
    unsigned int n = 8;
    int e;
    (void)p;
    if (call != QTN_SYSCALL_AUDIT_TOKEN) return 0;
    if ((e = copyin(arg, &r, sizeof r))) return e;
    struct proc *q = proc_find((int)r.pid);
    if (!q) return ESRCH;
    task_t task = proc_task(q);
    /* word 7 of an audit token is the pidversion: a pid that was reused names another process */
    if (!task || task_info(task, TASK_AUDIT_TOKEN, t, &n) != KERN_SUCCESS || t[7] != (uint32_t)r.pidversion)
        e = ESRCH;
    else
        e = r.token ? copyout(t, r.token, sizeof t) : 0;
    proc_rele(q);
    return e;
}

/* mpo_policy_syscall's slot, as in policy.c */
#define ANX_SLOT_POLICY_SYSCALL (0x3a8 / 8)
static const void *const anx_qtn_ops[512] = { [ANX_SLOT_POLICY_SYSCALL] = (const void *)anx_qtn_syscall };
static struct anx_policy_conf anx_qtn_conf = { "Quarantine", "Anathema Quarantine stand-in (audit token lookup)", 0, 0,
                                               anx_qtn_ops, 0, 0, 0, 0, 0 };
static unsigned int anx_qtn_handle;

/* runs on policy.c's registration thread, for the same reason as the AMFI policy */
void anx_qtn_register(void) {
    int e = mac_policy_register(&anx_qtn_conf, &anx_qtn_handle, 0);
    printf("AnathemaAMFI: policy \"Quarantine\" %s (%d): answers its audit token lookup (call %d)\n",
           e ? "not registered" : "registered", e, QTN_SYSCALL_AUDIT_TOKEN);
}

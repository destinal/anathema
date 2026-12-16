/* quarantine.c's policy syscall against stand-ins for the kernel calls it makes (tests/run.sh builds and runs it on
 * the host). What it checks: only call 182 writes anything; the token is the one task_info gives for the process
 * named by pid and pidversion; a gone or reused pid is ESRCH and leaves the caller's buffer alone (the old stand-in
 * answered 0 and left it alone, which tccd read as a token: PID[<text>]). */
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

/* the kernel calls, as user space stand-ins: user addresses are plain pointers here */
struct proc { int pid; uint32_t token[8]; };
static struct proc procs[2] = { { 305, { 501, 501, 20, 501, 20, 305, 100004, 774 } }, { 47, { 0, 0, 0, 0, 0, 47, 0, 9 } } };
static int live = 2, refs, fail_copyin;
static struct anx_policy_conf *registered;
#define copyin t_copyin
#define copyout t_copyout
#define proc_find t_proc_find
#define proc_rele t_proc_rele
#define proc_task t_proc_task
#define task_info t_task_info
#define mac_policy_register t_mac_policy_register
#include "../quarantine.c"
int t_copyin(const user_addr_t u, void *k, size_t n) { if (fail_copyin) return EFAULT; memcpy(k, (void *)u, n); return 0; }
int t_copyout(const void *k, user_addr_t u, size_t n) { memcpy((void *)u, k, n); return 0; }
struct proc *t_proc_find(int pid) {
    for (int i = 0; i < live; i++) if (procs[i].pid == pid) { refs++; return &procs[i]; }
    return 0;
}
int t_proc_rele(struct proc *p) { refs--; return 0; }
task_t t_proc_task(struct proc *p) { return (task_t)p; }
kern_return_t t_task_info(task_t t, int flavor, void *out, unsigned int *n) {
    assert(flavor == 15 && *n == 8);
    memcpy(out, ((struct proc *)t)->token, 32);
    return KERN_SUCCESS;
}
int t_mac_policy_register(struct anx_policy_conf *c, unsigned int *h, void *xd) { registered = c; return 0; }

static int call(int nr, uint64_t pid, uint64_t pidversion, uint32_t *out) {
    struct qtn_token_req r = { pid, pidversion, (user_addr_t)out };
    return anx_qtn_syscall(0, nr, (user_addr_t)&r);
}

int main(void) {
    uint32_t out[8];
    const void *const *ops;

    anx_qtn_register();
    assert(registered && !strcmp(registered->name, "Quarantine"));
    ops = registered->ops;
    for (int i = 0; i < 512; i++) assert(!ops[i] == (i != 0x3a8 / 8)); /* the policy syscall and no other hook */
    assert(ops[0x3a8 / 8] == (const void *)anx_qtn_syscall);

    /* every other call: 0 and nothing written, as before */
    memset(out, 0xaa, sizeof out);
    for (int nr = 0; nr < 300; nr++) if (nr != 182) assert(call(nr, 305, 774, out) == 0);
    for (int i = 0; i < 8; i++) assert(out[i] == 0xaaaaaaaa);

    /* the live process: its own token */
    assert(call(182, 305, 774, out) == 0 && !memcmp(out, procs[0].token, 32));
    assert(call(182, 47, 9, out) == 0 && !memcmp(out, procs[1].token, 32));
    /* a reused pid (other pidversion) and a gone one: ESRCH, nothing written */
    memset(out, 0xaa, sizeof out);
    assert(call(182, 305, 773, out) == ESRCH && out[0] == 0xaaaaaaaa);
    assert(call(182, 999, 1, out) == ESRCH && out[0] == 0xaaaaaaaa);
    /* no buffer: the lookup alone */
    assert(call(182, 305, 774, 0) == 0);
    assert(call(182, 305, 1, 0) == ESRCH);
    /* an unreadable request */
    fail_copyin = 1;
    assert(call(182, 305, 774, out) == EFAULT && out[0] == 0xaaaaaaaa);
    fail_copyin = 0;
    assert(refs == 0); /* every proc_find has its proc_rele */
    printf("ok\n");
    return 0;
}

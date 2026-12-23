/* host test for procs.h (process table, fork, exit) and call 4's answer (calls.h) */
#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
static int live;
static void *anx_mem_alloc(size_t n) { live++; return calloc(1, n); }
static void anx_mem_free(void *p, size_t n) { (void)n; live--; free(p); }
#include "../procs.h"
#include "../calls.h"
static int out(const void *k, uint64_t u, unsigned long n) { memcpy((void *)(uintptr_t)u, k, n); return 0; }

/* filter target's relations, and which sandbox a process is in */
static void relations(void) {
    static struct anx_procs t;
    int w;
    struct anx_prof *f = calloc(1, sizeof *f);
    f->refs = 9;
    assert(!anx_proc_apply(&t, 1, 1, f, 1, &w) && !anx_proc_apply(&t, 2, 2, f, 1, &w));
    assert(!anx_proc_fork(&t, 1, 3, 3) && !anx_proc_fork(&t, 3, 4, 4));
    uint64_t b1 = anx_proc_get(&t, 1)->box, b2 = anx_proc_get(&t, 2)->box, b4 = anx_proc_get(&t, 4)->box;
    assert(b1 && b2 && b1 != b2 && b4 == b1); /* the same profile twice is two sandboxes; a grandchild is in its own */
    struct anx_rel me = { 1, b1, 10, 5, 10, 0 }, child = { 3, b1, 11, 10, 10, 0 }, own = { 3, b1, 11, 10, 11, 0 },
                   grand = { 4, b1, 12, 11, 11, 0 }, parent = { 5, 0, 5, 1, 10, 0 }, out = { 6, 0, 6, 5, 6, 0 }, init = { 7, 0, 1, 0, 1, 1 };
    enum { SELF = 2, PGRP = 4, OTHERS = 8, CHILD = 16, SAME = 32, INIT = 64 };
    assert(anx_rel_is_self(anx_target_rel(&me, &me)) && !anx_rel_is_self(anx_target_rel(&me, &child)));
    assert(anx_target_rel(&me, &me) == (SELF | PGRP | SAME));
    assert(anx_target_rel(&me, &child) == (PGRP | CHILD | SAME) && anx_target_rel(&me, &own) == (OTHERS | CHILD | SAME));
    assert(anx_target_rel(&me, &grand) == (OTHERS | SAME) && anx_target_rel(&me, &parent) == PGRP);
    assert(anx_target_rel(&me, &out) == OTHERS && anx_target_rel(&me, &init) == (OTHERS | INIT));
    for (int i = 1; i < 5; i++) anx_proc_del(&t, i);
    assert(f->refs == 9 && !t.with_prof);
    free(f);
    assert(anx_task_op(3, 0) == 108 && anx_task_op(3, 1) == -1 && anx_task_op(0, 1) == 103 && anx_task_op(0, 0) == 103);
    assert(anx_task_op(1, 0) == 109 && anx_task_op(2, 0) == 107 && anx_task_op(4, 0) == -1);
}

int main(void) {
    relations();
    static struct anx_procs t;
    const char *path = "/Users/a/Library/Containers/com.example.app";
    struct anx_proc *p = anx_proc_add(&t, 100, 7);
    assert(p && anx_proc_add(&t, 100, 7) == p && t.count == 1 && !p->ctr);
    /* an unsandboxed parent gives nothing; an exec (same id) changes nothing */
    assert(!anx_proc_fork(&t, 5, 6, 8) && t.count == 1);
    assert(!anx_proc_fork(&t, 100, 100, 7) && t.count == 1);
    p->ctr = anx_ctr_new(path, (uint32_t)strlen(path));
    /* same bucket on purpose */
    assert(!anx_proc_fork(&t, 100, 100 + ANX_PROC_BUCKETS, 9) && t.count == 2);
    /* the child keeps the container when the parent is gone */
    anx_proc_del(&t, 100);
    assert(!anx_proc_get(&t, 100));
    p = anx_proc_get(&t, 100 + ANX_PROC_BUCKETS);
    assert(p && p->pid == 9 && p->ctr && !strcmp(p->ctr->path, path) && p->ctr->refs == 1);
    char buf[64];
    struct anx_call4 r = { 9, 0, (uintptr_t)buf, strlen(path) + 1, 0 };
    assert(sizeof r == 0x28 && sizeof(struct anx_call66) == 0x18);
    assert(!anx_call4_answer(&r, p->ctr->path, p->ctr->len, out) && !strcmp(buf, path));
    r.size = strlen(path), buf[0] = 'x';
    assert(anx_call4_answer(&r, p->ctr->path, p->ctr->len, out) == ANX_ENAMETOOLONG && buf[0] == 'x');
    anx_proc_del(&t, 100 + ANX_PROC_BUCKETS);
    anx_proc_del(&t, 100);
    /* the exec stash and call 51 (spec/17 §2.1) */
    {
        const char *s;
        assert(anx_call51_pick(0, 0, &s) == 96 && anx_call51_pick(0, 2, &s) == 22);
        assert(!anx_proc_stash(&t, 300, 30, "plugin", 6, "com.ex.ext", 10));
        struct anx_proc *e = anx_proc_get(&t, 300);
        assert(e && !e->sbx && !e->ctr && !e->prof);
        assert(!anx_call51_pick(e, 0, &s) && !strcmp(s, "plugin") && !anx_call51_pick(e, 1, &s) && !strcmp(s, "com.ex.ext"));
        assert(anx_call51_pick(e, 2, &s) == 22);
        /* a stash is no sandbox: a fork child gets nothing */
        assert(!anx_proc_fork(&t, 300, 301, 31) && !anx_proc_get(&t, 301));
        /* the next exec replaces it; an empty container id is ENODATA */
        assert(!anx_proc_stash(&t, 300, 30, "application", 11, "", 0));
        assert(!anx_call51_pick(e, 0, &s) && !strcmp(s, "application") && anx_call51_pick(e, 1, &s) == 96);
        anx_proc_unstash(e);
        assert(anx_call51_pick(e, 0, &s) == 96);
        assert(!anx_proc_stash(&t, 300, 30, "x", 1, "y", 1));
        anx_proc_del(&t, 300);
        /* the protected app-container index (call 75) */
        struct anx_pac *h = 0;
        int n = 0;
        assert(!anx_pac_add(&h, &n, "/Users/a/Library/Containers/x", 29) && n == 1);
        assert(anx_pac_add(&h, &n, "/Users/a/Library/Containers/x", 29) == 17 && n == 1);
        assert(!anx_pac_add(&h, &n, "/Users/a/Library/Containers/x2", 30) && n == 2);
        while (h) {
            struct anx_pac *c = h;
            h = c->next;
            anx_mem_free(c, sizeof *c + c->len + 1);
        }
    }
    assert(!t.count && !live);
    puts("procs_test: ok");
    return 0;
}

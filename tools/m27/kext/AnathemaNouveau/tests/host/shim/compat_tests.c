/* SPDX-License-Identifier: MIT */
/* Unit tests of the Linux API shim, built like nvkm (shim headers, no libc). compat_tests() returns the number of
 * failed checks; main.c (libc side) runs it. */
#include <linux/module.h>
#include <linux/list.h>
#include <linux/rbtree.h>
#include <linux/idr.h>
#include <linux/bitmap.h>
#include <linux/log2.h>
#include <linux/kref.h>
#include <linux/mutex.h>
#include <linux/wait.h>
#include <linux/completion.h>
#include <linux/workqueue.h>
#include <linux/string.h>
#include <linux/slab.h>

static int fails, checks;
#define CHECK(c) do { checks++; if (!(c)) { fails++; printk(KERN_ERR "FAIL %s:%d: %s\n", __FILE__, __LINE__, #c); } } while (0)

struct item { int v; struct list_head head; struct rb_node node; };

static void test_list(void)
{
	LIST_HEAD(a);
	LIST_HEAD(b);
	struct item it[6], *p, *t;
	int i, sum = 0, order[6], n = 0;
	for (i = 0; i < 6; i++) {
		it[i].v = i;
		list_add_tail(&it[i].head, i < 3 ? &a : &b);
	}
	CHECK(!list_empty(&a) && list_count_nodes(&a) == 3);
	list_splice_tail_init(&b, &a);
	CHECK(list_empty(&b) && list_count_nodes(&a) == 6);
	list_for_each_entry(p, &a, head)
		order[n++] = p->v;
	CHECK(n == 6 && order[0] == 0 && order[5] == 5);
	list_for_each_entry_safe(p, t, &a, head) {
		if (p->v & 1)
			list_del(&p->head);
	}
	list_for_each_entry_reverse(p, &a, head)
		sum = sum * 10 + p->v;
	CHECK(sum == 420);
	list_move(&it[4].head, &b);
	CHECK(list_first_entry(&b, struct item, head) == &it[4] && list_is_singular(&b));
	CHECK(list_first_entry_or_null(&a, struct item, head) == &it[0]);
	list_del_init(&it[0].head);
	list_del_init(&it[2].head);
	CHECK(list_empty(&a) && list_first_entry_or_null(&a, struct item, head) == NULL);
}

/* red-black properties: root black, no red node with a red child, equal black height; returns the height */
static int rb_check(struct rb_node *n, struct rb_node *parent, int *bad)
{
	int l, r;
	if (!n)
		return 1;
	if (n->rb_parent != parent)
		(*bad)++;
	if (n->rb_color == LK_RB_RED && ((n->rb_left && n->rb_left->rb_color == LK_RB_RED) ||
					  (n->rb_right && n->rb_right->rb_color == LK_RB_RED)))
		(*bad)++;
	l = rb_check(n->rb_left, n, bad);
	r = rb_check(n->rb_right, n, bad);
	if (l != r)
		(*bad)++;
	return l + (n->rb_color == LK_RB_BLACK);
}

static void rb_ins(struct rb_root *root, struct item *it)
{
	struct rb_node **link = &root->rb_node, *parent = NULL;
	while (*link) {
		struct item *o = rb_entry(*link, struct item, node);
		parent = *link;
		link = it->v < o->v ? &(*link)->rb_left : &(*link)->rb_right;
	}
	rb_link_node(&it->node, parent, link);
	rb_insert_color(&it->node, root);
}

static void test_rbtree(void)
{
	enum { N = 2000 };
	struct item *it = kcalloc(N, sizeof(*it), GFP_KERNEL);
	struct rb_root root = RB_ROOT;
	struct rb_node *n;
	u32 x = 12345;
	int i, bad = 0, prev = -1, count = 0, sorted = 1;
	for (i = 0; i < N; i++) {
		x = x * 1103515245 + 12345;
		it[i].v = (x >> 8) % 100000;
		rb_ins(&root, &it[i]);
	}
	CHECK(root.rb_node->rb_color == LK_RB_BLACK);
	rb_check(root.rb_node, NULL, &bad);
	CHECK(bad == 0);
	for (n = rb_first(&root); n; n = rb_next(n), count++) {
		int v = rb_entry(n, struct item, node)->v;
		if (v < prev)
			sorted = 0;
		prev = v;
	}
	CHECK(count == N && sorted);
	for (i = 0; i < N; i += 2)
		rb_erase(&it[i].node, &root);
	bad = 0;
	rb_check(root.rb_node, NULL, &bad);
	CHECK(bad == 0);
	count = 0;
	prev = 1 << 30;
	sorted = 1;
	for (n = rb_last(&root); n; n = rb_prev(n), count++) {
		int v = rb_entry(n, struct item, node)->v;
		if (v > prev)
			sorted = 0;
		prev = v;
	}
	CHECK(count == N / 2 && sorted);
	for (i = 1; i < N; i += 2)
		rb_erase(&it[i].node, &root);
	CHECK(RB_EMPTY_ROOT(&root));
	kfree(it);
}

static void test_idr(void)
{
	struct idr idr;
	struct ida ida;
	int a, b, c, id;
	void *p;
	idr_init(&idr);
	a = idr_alloc(&idr, (void *)0x10, 0, 0, GFP_KERNEL);
	b = idr_alloc(&idr, (void *)0x20, 0, 0, GFP_KERNEL);
	c = idr_alloc(&idr, (void *)0x30, 5, 7, GFP_KERNEL);
	CHECK(a == 0 && b == 1 && c == 5);
	CHECK(idr_find(&idr, 1) == (void *)0x20 && idr_find(&idr, 2) == NULL && idr_find(&idr, 100000) == NULL);
	CHECK(idr_remove(&idr, 0) == (void *)0x10);
	CHECK(idr_alloc(&idr, (void *)0x40, 0, 0, GFP_KERNEL) == 0);
	CHECK(idr_alloc(&idr, (void *)0x50, 5, 6, GFP_KERNEL) == -ENOSPC);
	id = 2;
	p = idr_get_next(&idr, &id);
	CHECK(p == (void *)0x30 && id == 5);
	for (int i = 0; i < 100; i++)
		idr_alloc(&idr, (void *)0x60, 0, 0, GFP_KERNEL);
	CHECK(idr_find(&idr, 102) == (void *)0x60);
	idr_destroy(&idr);
	ida_init(&ida);
	CHECK(ida_alloc_range(&ida, 3, 4, GFP_KERNEL) == 3);
	CHECK(ida_alloc_range(&ida, 3, 4, GFP_KERNEL) == 4);
	CHECK(ida_alloc_range(&ida, 3, 4, GFP_KERNEL) < 0);
	ida_free(&ida, 3);
	CHECK(ida_alloc_range(&ida, 3, 4, GFP_KERNEL) == 3);
	ida_destroy(&ida);
}

static void test_bitops(void)
{
	DECLARE_BITMAP(map, 200);
	unsigned long bit, n = 0;
	bitmap_zero(map, 200);
	set_bit(3, map);
	__set_bit(64, map);
	set_bit(199, map);
	CHECK(test_bit(3, map) && test_bit(64, map) && !test_bit(4, map));
	CHECK(find_first_bit(map, 200) == 3 && find_next_bit(map, 200, 4) == 64 && find_next_bit(map, 199, 65) == 199);
	CHECK(find_next_bit(map, 200, 200) == 200 && find_first_zero_bit(map, 200) == 0);
	for_each_set_bit(bit, map, 200)
		n += bit;
	CHECK(n == 3 + 64 + 199);
	CHECK(test_and_clear_bit(64, map) && !test_bit(64, map) && !test_and_clear_bit(64, map));
	CHECK(bitmap_weight(map, 200) == 2);
	bitmap_set(map, 10, 20);
	CHECK(bitmap_find_next_zero_area(map, 200, 0, 8, 7) == 32);
	CHECK(ffs(0) == 0 && ffs(0x10) == 5 && fls(0) == 0 && fls(0x80000000u) == 32 && __ffs(0x100) == 8);
	CHECK(__fls(0x100) == 8 && fls64(1ULL << 40) == 41 && hweight32(0xf0f0) == 8 && hweight8(0x1ff) == 8);
	CHECK(ilog2(1) == 0 && ilog2(4096) == 12 && ilog2(4097) == 12 && order_base_2(4097) == 13 && order_base_2(1) == 0);
	CHECK(roundup_pow_of_two(5) == 8 && rounddown_pow_of_two(5) == 4 && is_power_of_2(64) && !is_power_of_2(0));
	CHECK(GENMASK(7, 4) == 0xf0 && GENMASK_ULL(63, 62) == 0xc000000000000000ULL && BIT(5) == 32);
	CHECK(upper_32_bits(0x123456789aULL) == 0x12 && lower_32_bits(0x123456789aULL) == 0x3456789a);
	CHECK(DIV_ROUND_UP(9, 4) == 3 && ALIGN(0x1001, 0x1000) == 0x2000 && round_down(0x1fff, 0x1000) == 0x1000);
	CHECK(min(3, 7) == 3 && max_t(u8, 200, 100) == 200 && clamp(15, 0, 10) == 10);
	{
		u64 v = 1000003;
		u32 r = do_div(v, 10);
		CHECK(v == 100000 && r == 3);
	}
}

static int released;
static void kref_rel(struct kref *k) { (void)k; released++; }

static void test_kref(void)
{
	struct kref k;
	refcount_t r;
	kref_init(&k);
	kref_get(&k);
	CHECK(kref_put(&k, kref_rel) == 0 && released == 0);
	CHECK(kref_put(&k, kref_rel) == 1 && released == 1);
	refcount_set(&r, 1);
	CHECK(refcount_inc_not_zero(&r) && refcount_read(&r) == 2);
	CHECK(!refcount_dec_and_test(&r) && refcount_dec_and_test(&r));
	CHECK(!refcount_inc_not_zero(&r));
}

/* ---- locks and waits, across threads ---- */
static DEFINE_MUTEX(count_lock);
static DEFINE_SPINLOCK(spin);
static long counter, counter2;
static atomic_t done_threads;
static DECLARE_WAIT_QUEUE_HEAD(done_wq);

static void hammer(void *arg)
{
	(void)arg;
	for (int i = 0; i < 20000; i++) {
		mutex_lock(&count_lock);
		counter++;
		mutex_unlock(&count_lock);
		spin_lock(&spin);
		counter2 += 2;
		spin_unlock(&spin);
	}
	atomic_inc(&done_threads);
	wake_up_all(&done_wq);
}

static struct completion comp;
static void completer(struct work_struct *w) { (void)w; complete(&comp); }

static int work_runs;
static void counting_work(struct work_struct *w) { (void)w; work_runs++; }

static void test_sync(void)
{
	struct work_struct w1, w2;
	DECLARE_WAIT_QUEUE_HEAD(never);
	long left;
	for (int i = 0; i < 4; i++)
		CHECK(mk_thread_start(hammer, NULL) == 0);
	wait_event(done_wq, atomic_read(&done_threads) == 4);
	CHECK(counter == 4 * 20000 && counter2 == 2 * 4 * 20000);

	init_completion(&comp);
	INIT_WORK(&w1, completer);
	CHECK(queue_work(system_wq, &w1));
	CHECK(wait_for_completion_timeout(&comp, msecs_to_jiffies(5000)) > 0);

	INIT_WORK(&w2, counting_work);
	for (int i = 0; i < 10; i++) {
		schedule_work(&w2);
		flush_work(&w2);
	}
	CHECK(work_runs == 10);

	left = wait_event_timeout(never, false, msecs_to_jiffies(50));
	CHECK(left == 0);
	left = wait_event_timeout(never, true, msecs_to_jiffies(50));
	CHECK(left > 0);
}

static void test_string(void)
{
	char buf[16];
	long l;
	u32 u;
	char s[] = "a,bc,,d", *p = s, *t;
	int n = 0;
	CHECK(snprintf(buf, sizeof(buf), "%s-%04x", "nv", 0x124) == 7 && !strcmp(buf, "nv-0124"));
	CHECK(scnprintf(buf, 4, "%d", 123456) == 3 && !strcmp(buf, "123"));
	CHECK(kstrtol("-42", 10, &l) == 0 && l == -42);
	CHECK(kstrtou32("0x1f", 0, &u) == 0 && u == 0x1f);
	CHECK(kstrtou32("1f", 16, &u) == 0 && u == 0x1f);
	CHECK(kstrtou32("12z", 10, &u) == -EINVAL);
	CHECK(kstrtou32("99999999999", 10, &u) == -ERANGE);
	CHECK(strscpy(buf, "0123456789abcdefXYZ") == -E2BIG && strlen(buf) == 15);
	CHECK(strncasecmp("NvMSI", "nvmsi=0", 5) == 0 && strcmp("a", "b") < 0);
	while ((t = strsep(&p, ",")))
		n++;
	CHECK(n == 4);
	CHECK(strcspn("abc=d", ",=") == 3 && strchr("abc", 'c') && !strchr("abc", 'z'));
}

static void test_alloc(void)
{
	u8 *a = kmalloc(100, GFP_KERNEL), *b;
	int zero = 1;
	for (int i = 0; i < 100; i++)
		zero &= a[i] == 0;
	CHECK(a && zero && ksize(a) == 100);
	memset(a, 0x5a, 100);
	b = krealloc(a, 4000, GFP_KERNEL);
	CHECK(b && b[99] == 0x5a && b[100] == 0);
	kfree(b);
	b = kmemdup("hello", 6, GFP_KERNEL);
	CHECK(b && !strcmp((char *)b, "hello"));
	kfree(b);
	CHECK(kmalloc_array(1ULL << 62, 8, GFP_KERNEL) == NULL);
}

int compat_tests(int *nchecks)
{
	lk_sync_init();
	test_list();
	test_rbtree();
	test_idr();
	test_bitops();
	test_kref();
	test_sync();
	test_string();
	test_alloc();
	*nchecks = checks;
	return fails;
}

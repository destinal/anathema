/* SPDX-License-Identifier: MIT */
/* Red-black trees with the Linux interface: the caller walks rb_left/rb_right to find the place, links the node
 * there with rb_link_node and calls rb_insert_color to rebalance. Own implementation (compat/lib/rbtree.c, after
 * the textbook algorithm); the parent and colour are kept in separate fields. */
#ifndef ANV_LINUX_RBTREE_H
#define ANV_LINUX_RBTREE_H
#include <linux/types.h>
#include <linux/container_of.h>
struct rb_node {
	struct rb_node *rb_left;
	struct rb_node *rb_right;
	struct rb_node *rb_parent;
	int rb_color;		/* LK_RB_RED / LK_RB_BLACK; -1 while the node is in no tree (RB_CLEAR_NODE) */
};
#define LK_RB_RED 0
#define LK_RB_BLACK 1
struct rb_root { struct rb_node *rb_node; };
struct rb_root_cached { struct rb_root rb_root; struct rb_node *rb_leftmost; };
#define RB_ROOT (struct rb_root) { NULL }
#define RB_ROOT_CACHED (struct rb_root_cached) { { NULL }, NULL }
#define rb_entry(ptr, type, member) container_of(ptr, type, member)
#define rb_entry_safe(ptr, type, member) ({ __typeof__(ptr) ____p = (ptr); ____p ? rb_entry(____p, type, member) : NULL; })
#define RB_EMPTY_ROOT(r) (READ_ONCE((r)->rb_node) == NULL)
#define RB_EMPTY_NODE(n) ((n)->rb_color == -1)
#define RB_CLEAR_NODE(n) ((n)->rb_color = -1, (n)->rb_parent = (n)->rb_left = (n)->rb_right = NULL)
#define rb_parent(n) ((n)->rb_parent)
static inline void rb_link_node(struct rb_node *n, struct rb_node *parent, struct rb_node **link)
{
	n->rb_parent = parent;
	n->rb_color = LK_RB_RED;
	n->rb_left = n->rb_right = NULL;
	*link = n;
}
void rb_insert_color(struct rb_node *n, struct rb_root *root);
void rb_erase(struct rb_node *n, struct rb_root *root);
void rb_replace_node(struct rb_node *victim, struct rb_node *n, struct rb_root *root);
struct rb_node *rb_first(const struct rb_root *root);
struct rb_node *rb_last(const struct rb_root *root);
struct rb_node *rb_next(const struct rb_node *n);
struct rb_node *rb_prev(const struct rb_node *n);
#define rb_first_cached(r) ((r)->rb_leftmost)
static inline void rb_insert_color_cached(struct rb_node *n, struct rb_root_cached *r, bool leftmost)
{ if (leftmost) r->rb_leftmost = n; rb_insert_color(n, &r->rb_root); }
static inline void rb_erase_cached(struct rb_node *n, struct rb_root_cached *r)
{ if (r->rb_leftmost == n) r->rb_leftmost = rb_next(n); rb_erase(n, &r->rb_root); }
#define rbtree_postorder_for_each_entry_safe(pos, n, root, field) \
	for (pos = rb_entry_safe(lk_rb_first_postorder(root), __typeof__(*pos), field); \
	     pos && ({ n = rb_entry_safe(lk_rb_next_postorder(&pos->field), __typeof__(*pos), field); 1; }); pos = n)
struct rb_node *lk_rb_first_postorder(const struct rb_root *root);
struct rb_node *lk_rb_next_postorder(const struct rb_node *n);
#endif

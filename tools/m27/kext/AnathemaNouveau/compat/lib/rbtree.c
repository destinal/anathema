/* SPDX-License-Identifier: MIT */
/* Red-black tree balancing for the Linux rbtree interface, written after the textbook (CLRS) insert and delete
 * fix-ups. NULL children count as black leaves. */
#include <linux/rbtree.h>

#define RED LK_RB_RED
#define BLACK LK_RB_BLACK
static inline int color(const struct rb_node *n) { return n ? n->rb_color : BLACK; }

static void set_child(struct rb_root *root, struct rb_node *parent, struct rb_node *old, struct rb_node *n)
{
	if (!parent)
		root->rb_node = n;
	else if (parent->rb_left == old)
		parent->rb_left = n;
	else
		parent->rb_right = n;
}

static void rotate_left(struct rb_root *root, struct rb_node *x)
{
	struct rb_node *y = x->rb_right;
	x->rb_right = y->rb_left;
	if (y->rb_left)
		y->rb_left->rb_parent = x;
	y->rb_parent = x->rb_parent;
	set_child(root, x->rb_parent, x, y);
	y->rb_left = x;
	x->rb_parent = y;
}

static void rotate_right(struct rb_root *root, struct rb_node *x)
{
	struct rb_node *y = x->rb_left;
	x->rb_left = y->rb_right;
	if (y->rb_right)
		y->rb_right->rb_parent = x;
	y->rb_parent = x->rb_parent;
	set_child(root, x->rb_parent, x, y);
	y->rb_right = x;
	x->rb_parent = y;
}

void rb_insert_color(struct rb_node *z, struct rb_root *root)
{
	z->rb_color = RED;
	while (z->rb_parent && z->rb_parent->rb_color == RED) {
		struct rb_node *p = z->rb_parent, *g = p->rb_parent, *u;
		if (p == g->rb_left) {
			u = g->rb_right;
			if (color(u) == RED) {
				p->rb_color = BLACK;
				u->rb_color = BLACK;
				g->rb_color = RED;
				z = g;
				continue;
			}
			if (z == p->rb_right) {
				z = p;
				rotate_left(root, z);
				p = z->rb_parent;
			}
			p->rb_color = BLACK;
			g->rb_color = RED;
			rotate_right(root, g);
		} else {
			u = g->rb_left;
			if (color(u) == RED) {
				p->rb_color = BLACK;
				u->rb_color = BLACK;
				g->rb_color = RED;
				z = g;
				continue;
			}
			if (z == p->rb_left) {
				z = p;
				rotate_right(root, z);
				p = z->rb_parent;
			}
			p->rb_color = BLACK;
			g->rb_color = RED;
			rotate_left(root, g);
		}
	}
	root->rb_node->rb_color = BLACK;
}

/* restore the black height after removing a black node; x (maybe NULL) took its place under parent */
static void erase_fixup(struct rb_root *root, struct rb_node *x, struct rb_node *parent)
{
	while (x != root->rb_node && color(x) == BLACK) {
		if (x == parent->rb_left) {
			struct rb_node *w = parent->rb_right;
			if (color(w) == RED) {
				w->rb_color = BLACK;
				parent->rb_color = RED;
				rotate_left(root, parent);
				w = parent->rb_right;
			}
			if (color(w->rb_left) == BLACK && color(w->rb_right) == BLACK) {
				w->rb_color = RED;
				x = parent;
				parent = x->rb_parent;
			} else {
				if (color(w->rb_right) == BLACK) {
					w->rb_left->rb_color = BLACK;
					w->rb_color = RED;
					rotate_right(root, w);
					w = parent->rb_right;
				}
				w->rb_color = parent->rb_color;
				parent->rb_color = BLACK;
				if (w->rb_right)
					w->rb_right->rb_color = BLACK;
				rotate_left(root, parent);
				x = root->rb_node;
				break;
			}
		} else {
			struct rb_node *w = parent->rb_left;
			if (color(w) == RED) {
				w->rb_color = BLACK;
				parent->rb_color = RED;
				rotate_right(root, parent);
				w = parent->rb_left;
			}
			if (color(w->rb_right) == BLACK && color(w->rb_left) == BLACK) {
				w->rb_color = RED;
				x = parent;
				parent = x->rb_parent;
			} else {
				if (color(w->rb_left) == BLACK) {
					w->rb_right->rb_color = BLACK;
					w->rb_color = RED;
					rotate_left(root, w);
					w = parent->rb_left;
				}
				w->rb_color = parent->rb_color;
				parent->rb_color = BLACK;
				if (w->rb_left)
					w->rb_left->rb_color = BLACK;
				rotate_right(root, parent);
				x = root->rb_node;
				break;
			}
		}
	}
	if (x)
		x->rb_color = BLACK;
}

void rb_erase(struct rb_node *z, struct rb_root *root)
{
	struct rb_node *x, *xparent;
	int removed_color = z->rb_color;

	if (!z->rb_left || !z->rb_right) {
		x = z->rb_left ? z->rb_left : z->rb_right;
		xparent = z->rb_parent;
		set_child(root, z->rb_parent, z, x);
		if (x)
			x->rb_parent = xparent;
	} else {
		/* the successor y (no left child) takes z's place and colour */
		struct rb_node *y = z->rb_right;
		while (y->rb_left)
			y = y->rb_left;
		removed_color = y->rb_color;
		x = y->rb_right;
		if (y->rb_parent == z) {
			xparent = y;
		} else {
			xparent = y->rb_parent;
			xparent->rb_left = x;
			if (x)
				x->rb_parent = xparent;
			y->rb_right = z->rb_right;
			z->rb_right->rb_parent = y;
		}
		set_child(root, z->rb_parent, z, y);
		y->rb_parent = z->rb_parent;
		y->rb_left = z->rb_left;
		z->rb_left->rb_parent = y;
		y->rb_color = z->rb_color;
	}
	if (removed_color == BLACK)
		erase_fixup(root, x, xparent);
}

void rb_replace_node(struct rb_node *victim, struct rb_node *n, struct rb_root *root)
{
	*n = *victim;
	if (victim->rb_left)
		victim->rb_left->rb_parent = n;
	if (victim->rb_right)
		victim->rb_right->rb_parent = n;
	set_child(root, victim->rb_parent, victim, n);
}

struct rb_node *rb_first(const struct rb_root *root)
{
	struct rb_node *n = root->rb_node;
	if (n)
		while (n->rb_left)
			n = n->rb_left;
	return n;
}

struct rb_node *rb_last(const struct rb_root *root)
{
	struct rb_node *n = root->rb_node;
	if (n)
		while (n->rb_right)
			n = n->rb_right;
	return n;
}

struct rb_node *rb_next(const struct rb_node *n)
{
	struct rb_node *p;
	if (n->rb_right) {
		n = n->rb_right;
		while (n->rb_left)
			n = n->rb_left;
		return (struct rb_node *)n;
	}
	while ((p = n->rb_parent) && n == p->rb_right)
		n = p;
	return p;
}

struct rb_node *rb_prev(const struct rb_node *n)
{
	struct rb_node *p;
	if (n->rb_left) {
		n = n->rb_left;
		while (n->rb_right)
			n = n->rb_right;
		return (struct rb_node *)n;
	}
	while ((p = n->rb_parent) && n == p->rb_left)
		n = p;
	return p;
}

static struct rb_node *leftmost_leaf(const struct rb_node *n)
{
	for (;;) {
		if (n->rb_left)
			n = n->rb_left;
		else if (n->rb_right)
			n = n->rb_right;
		else
			return (struct rb_node *)n;
	}
}

struct rb_node *lk_rb_first_postorder(const struct rb_root *root)
{
	return root->rb_node ? leftmost_leaf(root->rb_node) : NULL;
}

struct rb_node *lk_rb_next_postorder(const struct rb_node *n)
{
	struct rb_node *p = n->rb_parent;
	if (p && n == p->rb_left && p->rb_right)
		return leftmost_leaf(p->rb_right);
	return p;
}

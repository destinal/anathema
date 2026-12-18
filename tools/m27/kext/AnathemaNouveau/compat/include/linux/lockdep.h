/* SPDX-License-Identifier: MIT */
/* no lock validator: the annotations compile to nothing */
#ifndef ANV_LINUX_LOCKDEP_H
#define ANV_LINUX_LOCKDEP_H
struct lock_class_key { int unused; };
#define lockdep_assert_held(l) do { (void)(l); } while (0)
#define lockdep_assert_not_held(l) do { (void)(l); } while (0)
#define lockdep_set_class(l, k) do { } while (0)
#define lockdep_set_class_and_name(l, k, n) do { } while (0)
#define lockdep_set_subclass(l, s) do { } while (0)
#define might_lock(l) do { } while (0)
#define SINGLE_DEPTH_NESTING 1
#endif

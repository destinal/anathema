// SPDX-License-Identifier: MIT
/* nocry-adbd: what differs between the systems it is built for (Linux, Darwin), in one place.
 * Included by adbd.h, so before anything else of the daemon. */
#ifndef NOCRY_ADBD_COMPAT_H
#define NOCRY_ADBD_COMPAT_H

#include <fcntl.h>
#include <poll.h>
#include <stdlib.h>
#include <sys/socket.h>
#include <sys/types.h>
#include <unistd.h>

#ifdef __linux__
#define ADBD_HAVE_USB 1 /* FunctionFS is Linux's */
#endif

#ifdef __APPLE__
/* Darwin has neither the SOCK_ flags nor accept4(); pipe2() only since macOS 27, newer than what
 * this is built for.  The flags are applied after the call instead: the daemon has one thread,
 * and fork_child() closes what a child is not meant to keep, so the gap matters to nobody. */
#define SOCK_CLOEXEC 0x10000000
#define SOCK_NONBLOCK 0x20000000
int compat_socket(int domain, int type, int protocol);
int compat_socketpair(int domain, int type, int protocol, int sv[2]);
int compat_accept4(int fd, struct sockaddr *addr, socklen_t *len, int flags);
int compat_pipe2(int fds[2], int flags);
/* Darwin's posix_openpt() takes O_RDWR and O_NOCTTY and answers EINVAL to anything more */
int compat_posix_openpt(int flags);
#define socket compat_socket
#define socketpair compat_socketpair
#define accept4 compat_accept4
#define pipe2 compat_pipe2
#define posix_openpt compat_posix_openpt

#define ADBD_ROOT_HOME "/var/root"
/* Darwin's poll() is documented not to support devices, and has a history of not working on
 * terminals; a serial line and the shells' terminals are what this daemon waits on.  select()
 * does work on them. */
#ifndef ADBD_POLL_SELECT
#define ADBD_POLL_SELECT 1
#endif
#else
#define ADBD_ROOT_HOME "/root"
#endif

#ifndef ADBD_POLL_SELECT
#define ADBD_POLL_SELECT 0
#endif

#if ADBD_POLL_SELECT
/* poll() by way of select(): POLLIN and POLLOUT only.  A hang-up or an error shows as readable
 * or writable, and the read or write that follows says which; the daemon relies on no more.
 * A descriptor select() cannot take gets POLLNVAL.  Can be asked for on Linux too
 * (-DADBD_POLL_SELECT=1), which is how the tests reach it. */
#include <sys/select.h>
int compat_poll(struct pollfd *p, nfds_t n, int timeout_ms);
#define poll compat_poll
#define ADBD_MAX_FDS FD_SETSIZE
#else
#define ADBD_MAX_FDS 4096
#endif

#endif

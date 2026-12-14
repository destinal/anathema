// SPDX-License-Identifier: MIT
/* nocry-adbd: what a system lacks, made from what it has (compat.h). */
#define _GNU_SOURCE
#include "adbd.h"

#include <errno.h>

#ifdef __APPLE__
#undef socket
#undef socketpair
#undef accept4
#undef pipe2
#undef posix_openpt

static int apply(int fd, int flags)
{
    if (fd < 0)
        return fd;
    if (((flags & SOCK_CLOEXEC) && set_cloexec(fd) < 0) || ((flags & SOCK_NONBLOCK) && set_nonblock(fd) < 0)) {
        int e = errno;
        close(fd);
        errno = e;
        return -1;
    }
    return fd;
}

static int apply2(int fds[2], int flags)
{
    if (apply(fds[0], flags) < 0) {
        int e = errno;
        close(fds[1]);
        errno = e;
        return -1;
    }
    if (apply(fds[1], flags) < 0) {
        int e = errno;
        close(fds[0]);
        errno = e;
        return -1;
    }
    return 0;
}

int compat_socket(int domain, int type, int protocol)
{
    int flags = type & (SOCK_CLOEXEC | SOCK_NONBLOCK);
    return apply(socket(domain, type & ~(SOCK_CLOEXEC | SOCK_NONBLOCK), protocol), flags);
}

int compat_socketpair(int domain, int type, int protocol, int sv[2])
{
    int flags = type & (SOCK_CLOEXEC | SOCK_NONBLOCK);
    if (socketpair(domain, type & ~(SOCK_CLOEXEC | SOCK_NONBLOCK), protocol, sv) < 0)
        return -1;
    return apply2(sv, flags);
}

int compat_accept4(int fd, struct sockaddr *addr, socklen_t *len, int flags)
{
    int a;

    /* an accepted socket inherits O_NONBLOCK from the listener here; it is set or cleared
     * explicitly, so that the result is what Linux gives */
    a = accept(fd, addr, len);
    if (a >= 0 && !(flags & SOCK_NONBLOCK)) {
        int fl = fcntl(a, F_GETFL);
        if (fl >= 0)
            fcntl(a, F_SETFL, fl & ~O_NONBLOCK);
    }
    return apply(a, flags);
}

int compat_pipe2(int fds[2], int flags)
{
    int f = 0;

    if (pipe(fds) < 0)
        return -1;
    if (flags & O_CLOEXEC)
        f |= SOCK_CLOEXEC;
    if (flags & O_NONBLOCK)
        f |= SOCK_NONBLOCK;
    return apply2(fds, f);
}

int compat_posix_openpt(int flags)
{
    return apply(posix_openpt(flags & (O_RDWR | O_NOCTTY)), flags & O_CLOEXEC ? SOCK_CLOEXEC : 0);
}
#endif /* __APPLE__ */

#if ADBD_POLL_SELECT
#undef poll

int compat_poll(struct pollfd *p, nfds_t n, int timeout_ms)
{
    fd_set rd, wr;
    struct timeval tv, *tvp = NULL;
    int max = -1, ready = 0, r;

    FD_ZERO(&rd);
    FD_ZERO(&wr);
    for (nfds_t i = 0; i < n; i++) {
        p[i].revents = 0;
        if (p[i].fd < 0)
            continue;
        if (p[i].fd >= FD_SETSIZE) {
            p[i].revents = POLLNVAL;
            ready++;
            continue;
        }
        if (p[i].events & POLLIN)
            FD_SET(p[i].fd, &rd);
        if (p[i].events & POLLOUT)
            FD_SET(p[i].fd, &wr);
        if (p[i].fd > max)
            max = p[i].fd;
    }
    if (ready)
        timeout_ms = 0;
    if (timeout_ms >= 0) {
        tv.tv_sec = timeout_ms / 1000;
        tv.tv_usec = (timeout_ms % 1000) * 1000;
        tvp = &tv;
    }
    r = select(max + 1, &rd, &wr, NULL, tvp);
    if (r < 0) {
        if (errno != EBADF)
            return -1;
        /* poll() names the descriptor that is not one, and so does this */
        for (nfds_t i = 0; i < n; i++)
            if (p[i].fd >= 0 && p[i].fd < FD_SETSIZE && fcntl(p[i].fd, F_GETFD) < 0) {
                p[i].revents = POLLNVAL;
                ready++;
            }
        return ready;
    }
    for (nfds_t i = 0; i < n; i++) {
        if (p[i].fd < 0 || p[i].fd >= FD_SETSIZE)
            continue;
        if (FD_ISSET(p[i].fd, &rd))
            p[i].revents |= POLLIN;
        if (FD_ISSET(p[i].fd, &wr))
            p[i].revents |= POLLOUT;
        if (p[i].revents)
            ready++;
    }
    return ready;
}
#endif

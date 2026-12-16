// SPDX-License-Identifier: MIT
/* nocry-adbd: say where the TCP port can be reached.  On a test PC without a screen anybody looks at, the operator
 * learns the address from the daemon's log or the machine's console (a serial console, or the screen in verbose
 * boot) instead of from a DHCP server's lease table.  Said at the start, whenever the set of addresses changes (a
 * lease came, went or moved, a static fallback was set), and again every ten minutes for someone who attached later. */
#define _GNU_SOURCE
#include "adbd.h"

#include <arpa/inet.h>
#include <fcntl.h>
#include <ifaddrs.h>
#include <net/if.h>
#include <netinet/in.h>
#include <stdio.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>

#define CHECK_EVERY 5
#define REPEAT_EVERY 600

static const char *console;
static char last[1024];
static long next_check, next_repeat;

void announce_use(const char *console_path)
{
    console = console_path;
}

int announce_wanted(void)
{
    return console != NULL;
}

/* "en0 192.168.1.20, en0 fe80::1%en0" for every interface that is up, loopback left out */
static void addresses(char *out, size_t cap)
{
    struct ifaddrs *ifa, *i;
    size_t n = 0;
    out[0] = 0;
    if (getifaddrs(&ifa) < 0)
        return;
    for (int pass = 0; pass < 2; pass++) /* IPv4 first: that is what one types */
        for (i = ifa; i; i = i->ifa_next) {
            char a[INET6_ADDRSTRLEN] = "";
            if (!i->ifa_addr || !(i->ifa_flags & IFF_UP) || (i->ifa_flags & IFF_LOOPBACK))
                continue;
            if (pass == 0 && i->ifa_addr->sa_family == AF_INET)
                inet_ntop(AF_INET, &((struct sockaddr_in *)i->ifa_addr)->sin_addr, a, sizeof(a));
            else if (pass == 1 && i->ifa_addr->sa_family == AF_INET6)
                inet_ntop(AF_INET6, &((struct sockaddr_in6 *)i->ifa_addr)->sin6_addr, a, sizeof(a));
            if (!a[0] || n + strlen(a) + strlen(i->ifa_name) + 8 >= cap)
                continue;
            n += (size_t)snprintf(out + n, cap - n, "%s%s %s%s%s", n ? ", " : "", i->ifa_name, a,
                                  strncmp(a, "fe80:", 5) == 0 ? "%" : "", strncmp(a, "fe80:", 5) == 0 ? i->ifa_name : "");
        }
    freeifaddrs(ifa);
}

static void say(const char *line)
{
    int fd;
    logmsg(LOG_INFO, "%s", line);
    if (!console)
        return;
    /* O_NONBLOCK: a console that cannot take it now loses the line rather than stalling every host */
    fd = open(console, O_WRONLY | O_NOCTTY | O_NONBLOCK | O_CLOEXEC);
    if (fd < 0)
        return;
    if (write(fd, "nocry-adbd: ", 12) < 0 || write(fd, line, strlen(line)) < 0 || write(fd, "\n", 1) < 0) {
        /* nothing to do: the log has it */
    }
    close(fd);
}

void announce_tick(void)
{
    char now_addrs[1024], line[1200];
    long t = now_seconds();
    int port;

    if (!console || t < next_check)
        return;
    next_check = t + CHECK_EVERY;
    addresses(now_addrs, sizeof(now_addrs));
    if (strcmp(now_addrs, last) == 0 && t < next_repeat)
        return;
    snprintf(last, sizeof(last), "%s", now_addrs);
    next_repeat = t + REPEAT_EVERY;
    port = tcp_first_port();
    if (!now_addrs[0])
        snprintf(line, sizeof(line), "no network address yet (adb port %d%s)", port, auth_wanted() ? ", key required" : "");
    else
        snprintf(line, sizeof(line), "adb port %d%s at: %s", port, auth_wanted() ? " (key required)" : " (NO authentication)", now_addrs);
    say(line);
}

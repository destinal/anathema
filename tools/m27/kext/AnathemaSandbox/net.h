/* AnathemaSandbox: the network hooks. Part of sandbox.c (it uses its anx_decide and anx_file).
 * What each asks, and what about, was compared with 27.3 from outside (a confined program, one rule at a time):
 *  - connect asks network-outbound about the remote address given and the socket's own local one, which matches
 *    "localhost" while it is not bound; sending on a connected socket is not asked again, nor is a socketpair;
 *  - an AF_UNIX socket is never asked about as a socket: bind and connect ask about its file;
 *  - a kernel control socket (AF_SYSTEM) is asked about by its control's name.
 * The kernel holds no socket lock at any of these hooks (public xnu, uipc_syscalls.c). */
#include <sys/socket.h>
#include <netinet/in.h>
#include <sys/kern_control.h>
#include <sys/kpi_socket.h>
#include <net/kpi_interface.h>
extern errno_t ctl_name_by_id(u_int32_t id, char *out_name, size_t maxsize);

/* one of this computer's own addresses. Not all of 127/8: 27.3 says no to 127.0.0.2 */
static int anx_own_addr(const struct sockaddr *a) {
    ifaddr_t i = ifaddr_withaddr(a);
    if (i) ifaddr_release(i);
    return i != 0;
}
static int anx_own4(struct in_addr ip) {
    struct sockaddr_in a = { sizeof a, AF_INET };
    a.sin_addr = ip;
    return !ip.s_addr || anx_own_addr((const struct sockaddr *)&a);
}
static int anx_own6(const struct sockaddr_in6 *s) {
    struct sockaddr_in6 a = { sizeof a, AF_INET6 };
    a.sin6_addr = s->sin6_addr;
    const uint32_t *w = s->sin6_addr.s6_addr32;
    if (!w[0] && !w[1] && !w[2] && !w[3]) return 1;
    if (!w[0] && !w[1] && w[2] == htonl(0xffff)) { /* ::ffff:1.2.3.4 */
        struct in_addr ip = { w[3] };
        return anx_own4(ip);
    }
    if (s->sin6_addr.s6_addr[0] == 0xfe && (s->sin6_addr.s6_addr[1] & 0xc0) == 0x80) {
        /* the interface list has a link-local address with its interface in the second word, with or without the scope */
        if (s->sin6_scope_id) a.sin6_addr.s6_addr16[1] = htons((uint16_t)s->sin6_scope_id);
        if (anx_own_addr((const struct sockaddr *)&a)) return 1;
        a.sin6_scope_id = ntohs(a.sin6_addr.s6_addr16[1]);
    }
    return anx_own_addr((const struct sockaddr *)&a);
}

/* one side of a socket, from an address the kernel copied in (sa_len bytes) */
static void anx_side(struct anx_sbside *d, const struct sockaddr *sa, int domain) {
    if (!sa) return;
    if (sa->sa_family == AF_INET && sa->sa_len >= 8) {
        const struct sockaddr_in *i = (const struct sockaddr_in *)sa;
        d->fam = 4, d->port = ntohs(i->sin_port), d->local = (uint8_t)anx_own4(i->sin_addr);
    } else if (sa->sa_family == AF_INET6 && sa->sa_len >= sizeof(struct sockaddr_in6)) {
        const struct sockaddr_in6 *i = (const struct sockaddr_in6 *)sa;
        d->fam = 6, d->port = ntohs(i->sin6_port), d->local = (uint8_t)anx_own6(i);
    } else if (domain == AF_INET || domain == AF_INET6) {
        d->fam = domain == AF_INET ? 4 : 6; /* the wrong family for the socket: a rule about any address still holds */
    }
}

/* the log's subject: "192.0.2.1:80", "[2001:db8:0:0:0:0:0:1]:80", the control's name, or the domain */
static void anx_addr_text(char *b, size_t cap, const struct sockaddr *sa, const struct anx_sbside *d, const char *ctl, int domain) {
    size_t at = 0;
    b[0] = 0;
    if (ctl) anx_strlcpy(b, ctl, cap);
    else if (d->fam == 4 && sa && sa->sa_family == AF_INET) {
        uint32_t ip = ntohl(((const struct sockaddr_in *)sa)->sin_addr.s_addr);
        for (int i = 24; i >= 0; i -= 8) {
            at += anx_fmt_u(b + at, cap - at, ip >> i & 255);
            at = anx_cat(b, cap, at, i ? "." : ":");
        }
        anx_fmt_u(b + at, cap - at, d->port);
    } else if (d->fam == 6 && sa && sa->sa_family == AF_INET6) {
        const struct sockaddr_in6 *s = (const struct sockaddr_in6 *)sa;
        at = anx_cat(b, cap, at, "[");
        for (int i = 0; i < 8; i++) {
            at += anx_xhex(b + at, ntohs(s->sin6_addr.s6_addr16[i]), 4), b[at] = 0; /* 47 bytes in all */
            at = anx_cat(b, cap, at, i < 7 ? ":" : "]:");
        }
        anx_fmt_u(b + at, cap - at, d->port);
    } else {
        at = anx_cat(b, cap, at, "socket of domain ");
        anx_fmt_u(b + at, cap - at, (uint64_t)domain);
    }
}

/* operation op about a socket: so, or (a flow of the user-space stack) only its numbers. local / remote: the address
 * the call brought for that side, NULL: the socket's own local one, and none for remote */
static int anx_net(int op, socket_t so, int domain, int type, int protocol, const struct sockaddr *local, const struct sockaddr *remote) {
    struct proc *p = current_proc();
    struct anx_ctr *c;
    struct anx_prof *f = anx_prof_get_for(p, &c, &op, 1);
    if (!f) return 0;
    uint64_t t0 = mach_absolute_time();
    int e = 0;
    struct anx_sbsock s = { domain, type, protocol };
    if (so && sock_gettype(so, &s.domain, &s.type, &s.protocol)) s.domain = -1;
    if (s.domain != AF_UNIX) {
        struct sockaddr_storage own;
        char who[20], subj[72], ctl[96]; /* MAX_KCTL_NAME */
        struct anx_sbq q = { 0 };
        if (so && !local) {
            bzero(&own, sizeof own);
            if (!sock_getsockname(so, (struct sockaddr *)&own, sizeof own)) local = (const struct sockaddr *)&own;
        }
        anx_side(&s.side[0], local, s.domain);
        anx_side(&s.side[1], remote, s.domain);
        q.op = op;
        q.sock = &s;
        ctl[0] = 0;
        if (remote && remote->sa_family == AF_SYSTEM && remote->sa_len >= sizeof(struct sockaddr_ctl)) {
            const struct sockaddr_ctl *k = (const struct sockaddr_ctl *)remote;
            if (!ctl_name_by_id(k->sc_id, ctl, sizeof ctl)) q.name = ctl, q.name_id = ANX_F_CONTROL_NAME, q.nlen = (uint32_t)strlen(ctl);
        }
        anx_addr_text(subj, sizeof subj, remote ? remote : local, &s.side[remote != 0], ctl[0] ? ctl : 0, s.domain);
        proc_selfname(who, sizeof who);
        e = anx_decide(p, who, f, c, &q, subj, 0, 0, 0, 0);
    }
    anx_prof_put(f, c);
    anx_opc_add(op, ns, mach_absolute_time() - t0);
    return e;
}

static int anx_s_connect(kauth_cred_t cred, socket_t so, void *label, const struct sockaddr *to) {
    if (!anx_eval_on) return anx_h_socket_check_connect((uint64_t)cred, (uint64_t)so, (uint64_t)label, (uint64_t)to, 0, 0);
    return anx_net(ANX_OP_NETWORK_OUTBOUND, so, 0, 0, 0, 0, to);
}
static int anx_s_bind(kauth_cred_t cred, socket_t so, void *label, const struct sockaddr *to) {
    if (!anx_eval_on) return anx_h_socket_check_bind((uint64_t)cred, (uint64_t)so, (uint64_t)label, (uint64_t)to, 0, 0);
    return anx_net(ANX_OP_NETWORK_BIND, so, 0, 0, 0, to, 0);
}
/* receive: only a socket that is neither connected nor of a connected kind gets here (recv on an open UDP port) */
static int anx_s_listen(kauth_cred_t cred, socket_t so, void *label) {
    if (!anx_eval_on) return anx_h_socket_check_listen((uint64_t)cred, (uint64_t)so, (uint64_t)label, 0, 0, 0);
    return anx_net(ANX_OP_NETWORK_INBOUND, so, 0, 0, 0, 0, 0);
}
static int anx_s_receive(kauth_cred_t cred, socket_t so, void *label) {
    if (!anx_eval_on) return anx_h_socket_check_receive((uint64_t)cred, (uint64_t)so, (uint64_t)label, 0, 0, 0);
    return anx_net(ANX_OP_NETWORK_INBOUND, so, 0, 0, 0, 0, 0);
}
static int anx_s_send(kauth_cred_t cred, socket_t so, void *label, const struct sockaddr *to) {
    if (!anx_eval_on) return anx_h_socket_check_send((uint64_t)cred, (uint64_t)so, (uint64_t)label, (uint64_t)to, 0, 0);
    return to ? anx_net(ANX_OP_NETWORK_OUTBOUND, so, 0, 0, 0, 0, to) : 0; /* sendfile: a connected socket, asked at connect */
}
/* Network.framework's flows through the user-space stack have no socket: the kernel says the address, type and protocol.
 * The other side is not known, so a rule about it does not match (27.3: a connection to 192.0.2.1 passes
 * (deny network-outbound (local ip))). */
static int anx_w_connect(kauth_cred_t cred, void *flow, const struct sockaddr *to, int type, int protocol) {
    if (!anx_eval_on) return anx_h_skywalk_flow_check_connect((uint64_t)cred, (uint64_t)flow, (uint64_t)to, (uint64_t)type, (uint64_t)protocol, 0);
    return anx_net(ANX_OP_NETWORK_OUTBOUND, 0, to ? to->sa_family : -1, type, protocol, 0, to);
}
static int anx_w_listen(kauth_cred_t cred, void *flow, const struct sockaddr *at, int type, int protocol) {
    if (!anx_eval_on) return anx_h_skywalk_flow_check_listen((uint64_t)cred, (uint64_t)flow, (uint64_t)at, (uint64_t)type, (uint64_t)protocol, 0);
    return anx_net(ANX_OP_NETWORK_INBOUND, 0, at ? at->sa_family : -1, type, protocol, at, 0);
}
/* unix sockets: their file is the subject, as in the file hooks. The kernel has let go of the socket (uipc_usrreq.c) */
static int anx_u_connect(kauth_cred_t cred, struct vnode *vp, void *label, socket_t so) {
    if (!anx_eval_on) return anx_h_vnode_check_uipc_connect((uint64_t)cred, (uint64_t)vp, (uint64_t)label, (uint64_t)so, 0, 0);
    static const int ops[] = { ANX_OP_NETWORK_OUTBOUND };
    return anx_file(ops, 1, vp, 0, 0, 0);
}
static int anx_u_bind(kauth_cred_t cred, struct vnode *dvp, void *dlabel, struct componentname *cnp, struct vnode_attr *vap) {
    if (!anx_eval_on) return anx_h_vnode_check_uipc_bind((uint64_t)cred, (uint64_t)dvp, (uint64_t)dlabel, (uint64_t)cnp, (uint64_t)vap, 0);
    static const int ops[] = { ANX_OP_NETWORK_BIND };
    return cnp ? anx_file(ops, 1, dvp, cnp->cn_nameptr, cnp->cn_namelen, VSOCK) : 0; /* file-write-create was asked by create */
}

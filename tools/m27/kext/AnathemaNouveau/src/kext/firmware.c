// firmware.c: NVIDIA's GM20x firmware for nvkm, by nvkm's path (firmware.h): a chip's whole set from the files the kext
// embeds (local builds only) or from the runtime path the installer fills, every file checked against the pinned
// table (tools/firmware.list -> tools/gen-fwpins.sh) before nvkm sees a byte; or nothing at all, and one line saying
// which file is missing or refused and where it belongs.
//
// Builds we distribute embed nothing (ANV_NO_FIRMWARE=1): NVIDIA's files reach the machine only through the installer,
// fetched there from linux-firmware (tools/install-firmware.sh). Plain C on mk.h and a file-access table (anv_fw_ops),
// so the host tests run the same code against a temporary directory.
//
// The SHA-256 is NVClean's (src/nvos/firmware.c, branch agent/nvclean, MIT), with NVIDIA's NvU* types replaced.
// SPDX-License-Identifier: MIT
#include "firmware.h"
#include "../os/mk.h"

static const uint32_t K[64] = {
    0x428a2f98,0x71374491,0xb5c0fbcf,0xe9b5dba5,0x3956c25b,0x59f111f1,0x923f82a4,0xab1c5ed5,0xd807aa98,0x12835b01,
    0x243185be,0x550c7dc3,0x72be5d74,0x80deb1fe,0x9bdc06a7,0xc19bf174,0xe49b69c1,0xefbe4786,0x0fc19dc6,0x240ca1cc,
    0x2de92c6f,0x4a7484aa,0x5cb0a9dc,0x76f988da,0x983e5152,0xa831c66d,0xb00327c8,0xbf597fc7,0xc6e00bf3,0xd5a79147,
    0x06ca6351,0x14292967,0x27b70a85,0x2e1b2138,0x4d2c6dfc,0x53380d13,0x650a7354,0x766a0abb,0x81c2c92e,0x92722c85,
    0xa2bfe8a1,0xa81a664b,0xc24b8b70,0xc76c51a3,0xd192e819,0xd6990624,0xf40e3585,0x106aa070,0x19a4c116,0x1e376c08,
    0x2748774c,0x34b0bcb5,0x391c0cb3,0x4ed8aa4a,0x5b9cca4f,0x682e6ff3,0x748f82ee,0x78a5636f,0x84c87814,0x8cc70208,
    0x90befffa,0xa4506ceb,0xbef9a3f7,0xc67178f2 };
#define ROR(x, n) (((x) >> (n)) | ((x) << (32 - (n))))

static void sha256_block(uint32_t h[8], const uint8_t *p)
{
    uint32_t w[64], a, b, c, d, e, f, g, hh, i;
    for (i = 0; i < 16; i++) w[i] = (uint32_t)p[4*i] << 24 | (uint32_t)p[4*i+1] << 16 | (uint32_t)p[4*i+2] << 8 | p[4*i+3];
    for (i = 16; i < 64; i++) {
        uint32_t s0 = ROR(w[i-15], 7) ^ ROR(w[i-15], 18) ^ (w[i-15] >> 3);
        uint32_t s1 = ROR(w[i-2], 17) ^ ROR(w[i-2], 19) ^ (w[i-2] >> 10);
        w[i] = w[i-16] + s0 + w[i-7] + s1;
    }
    a = h[0]; b = h[1]; c = h[2]; d = h[3]; e = h[4]; f = h[5]; g = h[6]; hh = h[7];
    for (i = 0; i < 64; i++) {
        uint32_t t1 = hh + (ROR(e, 6) ^ ROR(e, 11) ^ ROR(e, 25)) + ((e & f) ^ (~e & g)) + K[i] + w[i];
        uint32_t t2 = (ROR(a, 2) ^ ROR(a, 13) ^ ROR(a, 22)) + ((a & b) ^ (a & c) ^ (b & c));
        hh = g; g = f; f = e; e = d + t1; d = c; c = b; b = a; a = t1 + t2;
    }
    h[0] += a; h[1] += b; h[2] += c; h[3] += d; h[4] += e; h[5] += f; h[6] += g; h[7] += hh;
}

void anv_fw_sha256(const uint8_t *data, uint64_t len, uint8_t out[32])
{
    uint32_t h[8] = { 0x6a09e667,0xbb67ae85,0x3c6ef372,0xa54ff53a,0x510e527f,0x9b05688c,0x1f83d9ab,0x5be0cd19 };
    uint8_t tail[128] = { 0 };
    uint64_t i, full = len & ~63ULL, rest = len - full, bits = len * 8;
    unsigned n;
    for (i = 0; i < full; i += 64) sha256_block(h, data + i);
    mk_memcpy(tail, data + full, rest);
    tail[rest] = 0x80;
    n = rest < 56 ? 64 : 128;
    for (i = 0; i < 8; i++) tail[n - 1 - i] = (uint8_t)(bits >> (8 * i));
    sha256_block(h, tail);
    if (n == 128) sha256_block(h, tail + 64);
    for (i = 0; i < 8; i++) { out[4*i] = h[i] >> 24; out[4*i+1] = h[i] >> 16; out[4*i+2] = h[i] >> 8; out[4*i+3] = h[i]; }
}

// ---- the pinned table ------------------------------------------------------------------------------------------------
static int str_eq(const char *a, const char *b)
{
    while (*a && *a == *b) { a++; b++; }
    return *a == *b;
}

static uint32_t str_len(const char *s)
{
    uint32_t n = 0;
    while (s[n]) n++;
    return n;
}

static void fmt(char *buf, uint32_t size, const char *f, ...) __attribute__((format(printf, 3, 4)));
static void fmt(char *buf, uint32_t size, const char *f, ...)
{
    va_list ap;
    va_start(ap, f);
    mk_vsnprintf(buf, size, f, ap);
    va_end(ap);
}

const struct anv_fw_pin *anv_fw_pin_find(const struct anv_fw_pin *pins, const char *name)
{
    for (uint32_t i = 0; pins[i].name; i++)
        if (str_eq(pins[i].name, name)) return &pins[i];
    return 0;
}

uint32_t anv_fw_count(const struct anv_fw_file *table, uint64_t *bytes)
{
    uint32_t i;
    *bytes = 0;
    for (i = 0; table[i].name; i++) *bytes += table[i].size;
    return i;
}

static void hex(const uint8_t h[32], char out[65])
{
    static const char x[] = "0123456789abcdef";
    for (int i = 0; i < 32; i++) { out[2*i] = x[h[i] >> 4]; out[2*i+1] = x[h[i] & 15]; }
    out[64] = 0;
}

// 0: the bytes are the pinned file; else why not (in why)
static int check(const struct anv_fw_pin *p, const void *data, uint64_t size, const char *where, char *why, uint32_t n)
{
    uint8_t got[32];
    char a[65], b[65];
    if (size != p->size) {
        fmt(why, n, "is %llu bytes, the pinned file has %u", (unsigned long long)size, p->size);
        return 1;
    }
    anv_fw_sha256((const uint8_t *)data, size, got);
    if (!mk_memcmp(got, p->sha256, 32)) return 0;
    hex(got, a);
    hex(p->sha256, b);
    mk_log("firmware %s: SHA-256 %s does not match the pinned %s; refused", where, a, b);
    fmt(why, n, "has the wrong SHA-256 (%.16s..., pinned %.16s...)", a, b);
    return 1;
}

// ---- the store -------------------------------------------------------------------------------------------------------
void anv_fw_store_init(struct anv_fw_store *s, const struct anv_fw_pin *pins, const struct anv_fw_file *embedded,
                       const struct anv_fw_ops *ops, const char *base, uint32_t owner)
{
    mk_memset(s, 0, sizeof(*s));
    s->pins = pins;
    s->embedded = embedded;
    s->ops = ops;
    s->base = base;
    s->owner = owner;
    fmt(s->status, sizeof(s->status), "not requested");
}

// "nvidia/<chip>/..." -> chip; 0 if the name has no such form
static int chip_of(const char *name, char out[8])
{
    static const char pre[] = "nvidia/";
    uint32_t i, k;
    for (i = 0; pre[i]; i++)
        if (name[i] != pre[i]) return 0;
    for (k = 0; name[i] && name[i] != '/' && k < 7; i++, k++) out[k] = name[i];
    out[k] = 0;
    return k > 0 && name[i] == '/';
}

static int in_chip(const char *name, const char *chip)
{
    char c[8];
    return chip_of(name, c) && str_eq(c, chip);
}

static int slot(struct anv_fw_store *s, const char *chip)
{
    int i;
    for (i = 0; i < ANV_FW_CHIPS && s->chip[i].chip[0]; i++)
        if (str_eq(s->chip[i].chip, chip)) return i;
    if (i == ANV_FW_CHIPS) return -1;
    mk_memcpy(s->chip[i].chip, chip, str_len(chip) + 1);
    return i;
}

// Every directory from base down to the file's own: there, a directory, root's, not writable by group or others.
// 0, or ANV_FW_ENOENT (with *missing the directory) or 1, with why.
static int dirs_ok(struct anv_fw_store *s, char *path, char *why, uint32_t n)
{
    struct anv_fw_stat st;
    for (uint32_t i = str_len(s->base); path[i]; i++) {
        if (path[i] != '/') continue;
        path[i] = 0;
        mk_memset(&st, 0, sizeof(st));
        int e = s->ops->stat(s->ops->ctx, path, &st), r = 0;
        if (e == ANV_FW_ENOENT) { fmt(why, n, "%s is not there", path); r = ANV_FW_ENOENT; }
        else if (e) { fmt(why, n, "%s cannot be looked up (error %d)", path, e); r = 1; }
        else if (st.type != ANV_FW_DIR) { fmt(why, n, "%s is not a directory (a link or a file); refused", path); r = 1; }
        else if (st.uid != s->owner) { fmt(why, n, "%s is owned by uid %u, not root; refused", path, st.uid); r = 1; }
        else if (st.mode & 022) {
            fmt(why, n, "%s is writable by group or others (mode %03o); refused", path, st.mode & 07777);
            r = 1;
        }
        path[i] = '/';
        if (r) return r;
    }
    return 0;
}

// One file from the runtime path into memory of the pinned size; 0 or ANV_FW_ENOENT/1 with why.
static int runtime_file(struct anv_fw_store *s, uint32_t i, char *why, uint32_t n)
{
    const struct anv_fw_pin *p = &s->pins[i];
    struct anv_fw_stat st;
    char path[256];
    void *f = 0, *buf;
    uint64_t got = 0;
    int e;

    fmt(path, sizeof(path), "%s/firmware/%s", s->base, p->name);
    if ((e = dirs_ok(s, path, why, n))) return e;
    mk_memset(&st, 0, sizeof(st));
    if ((e = s->ops->open(s->ops->ctx, path, &f, &st))) {
        if (e == ANV_FW_ENOENT) fmt(why, n, "%s is missing", path);
        else fmt(why, n, "%s cannot be opened (error %d; a link?); refused", path, e);
        return e == ANV_FW_ENOENT ? e : 1;
    }
    e = 1;
    if (st.type != ANV_FW_REG) fmt(why, n, "%s is not a regular file; refused", path);
    else if (st.uid != s->owner) fmt(why, n, "%s is owned by uid %u, not root; refused", path, st.uid);
    else if (st.mode & 022) fmt(why, n, "%s is writable by group or others (mode %03o); refused", path, st.mode & 07777);
    else if (st.size > p->size)
        fmt(why, n, "%s is %llu bytes, larger than the pinned %u; refused, not read", path,
            (unsigned long long)st.size, p->size);
    else if (!(buf = mk_alloc(p->size))) fmt(why, n, "%s: no memory for %u bytes", path, p->size);
    else {
        // never more than the pinned size, whatever the file does after the check above
        char reason[120];
        int r = s->ops->read(s->ops->ctx, f, buf, p->size, &got);
        if (r) fmt(why, n, "%s cannot be read (error %d)", path, r);
        else if (check(p, buf, got, path, reason, sizeof(reason))) fmt(why, n, "%s %s; refused", path, reason);
        else {
            s->data[i] = buf;
            s->owned[i] = 1;
            e = 0;
        }
        if (e) mk_free(buf, p->size);
    }
    s->ops->close(s->ops->ctx, f);
    return e;
}

static void drop(struct anv_fw_store *s, const char *chip)
{
    for (uint32_t i = 0; s->pins[i].name && i < ANV_FW_MAX; i++) {
        if (!in_chip(s->pins[i].name, chip)) continue;
        if (s->owned[i]) mk_free((void *)s->data[i], s->pins[i].size);
        s->data[i] = 0;
        s->owned[i] = 0;
    }
}

int anv_fw_load_chip(struct anv_fw_store *s, const char *chip)
{
    char why[200], up[8];
    uint32_t i, count = 0, emb = 0, run = 0;
    int k = slot(s, chip), missing = 0;

    if (k < 0) return ANV_FW_ABSENT;
    if (s->chip[k].state != ANV_FW_UNTRIED) return s->chip[k].state;
    for (i = 0; chip[i] && i < 7; i++) up[i] = chip[i] >= 'a' && chip[i] <= 'z' ? chip[i] - 32 : chip[i];
    up[i] = 0;
    why[0] = 0;
    for (i = 0; s->pins[i].name; i++) {
        const struct anv_fw_pin *p = &s->pins[i];
        if (!in_chip(p->name, chip)) continue;
        if (i >= ANV_FW_MAX) { fmt(why, sizeof(why), "more pinned files than the store holds"); break; }
        count++;
        // a local build's embedded copy wins, if it is the pinned file
        for (uint32_t j = 0; s->embedded && s->embedded[j].name; j++) {
            const struct anv_fw_file *f = &s->embedded[j];
            char w[160];
            if (!str_eq(f->name, p->name)) continue;
            if (!check(p, f->data, f->size, f->name, w, sizeof(w))) s->data[i] = f->data;
            else mk_log("firmware %s in the kext %s; refused (trying %s)", f->name, w, s->ops ? "the runtime path" : "nothing else");
            break;
        }
        if (s->data[i]) { emb++; continue; }
        if (!s->ops) { fmt(why, sizeof(why), "%s is not in this kext and it reads no runtime path", p->name); break; }
        int e = runtime_file(s, i, why, sizeof(why));
        if (e) { missing = e == ANV_FW_ENOENT; break; }
        run++;
    }
    if (!why[0] && !count) fmt(why, sizeof(why), "nothing is pinned for nvidia/%s", chip);
    if (why[0]) {
        drop(s, chip);
        s->chip[k].state = ANV_FW_ABSENT;
        fmt(s->status, sizeof(s->status), "absent: %s", why);
        mk_log("no 3D or compute on this %s: %s. NVIDIA's firmware (%s) belongs in %s/firmware/nvidia/%s/, one "
               "file per nvkm name; the Anathema installer puts it there (tools/install-firmware.sh). The display "
               "works without it", up, why, anv_fw_source, s->base, chip);
        mk_trace_pin_error("firmware: %s %s", missing ? "missing" : "refused", why);
        return ANV_FW_ABSENT;
    }
    s->chip[k].state = ANV_FW_LOADED;
    s->chip[k].embedded = emb;
    s->chip[k].runtime = run;
    fmt(s->status, sizeof(s->status), "%s: %u files (%u embedded, %u from %s/firmware), SHA-256 pinned (%s)", up,
        count, emb, run, s->base, anv_fw_source);
    mk_log("firmware for %s", s->status);
    mk_trace_pin("firmware: %s, %u embedded, %u from the runtime path", up, emb, run);
    return ANV_FW_LOADED;
}

const void *anv_fw_get(struct anv_fw_store *s, const char *name, uint64_t *size)
{
    const struct anv_fw_pin *p = anv_fw_pin_find(s->pins, name);
    char chip[8];
    int k;
    *size = 0;
    if (!p || !chip_of(name, chip)) {
        mk_log("firmware %s requested: not on the pinned list", name);
        return 0;
    }
    if ((k = slot(s, chip)) < 0) return 0;
    if (s->chip[k].state == ANV_FW_UNTRIED) anv_fw_load_chip(s, chip);
    if (s->chip[k].state != ANV_FW_LOADED) return 0;
    *size = p->size;
    return s->data[p - s->pins];
}

void anv_fw_store_free(struct anv_fw_store *s)
{
    for (int k = 0; k < ANV_FW_CHIPS; k++)
        if (s->chip[k].chip[0]) drop(s, s->chip[k].chip);
    mk_memset(s->chip, 0, sizeof(s->chip));
}

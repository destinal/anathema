// SPDX-License-Identifier: MIT
/* nocry-adbd: adb's own public-key authentication, for TCP hosts when --auth-keys is given.
 *
 * The host answers the daemon's 20-byte random token with an RSA PKCS#1 v1.5 signature, made with its key
 * (~/.android/adbkey, or a file in ADB_VENDOR_KEYS) as if the token were a SHA-1 digest.  The daemon accepts the host
 * when the signature verifies against one of the public keys in the keys file.  Public keys are in adb's format:
 * one per line, base64 of { u32 words (64), u32 n0inv (-1/n mod 2^32), u32 n[64], u32 rr[64] (R^2 mod n),
 * u32 e (3 or 65537) }, all little endian, then a space and a comment ("user@host").  `adb keygen FILE` writes such a
 * pair.  RSA-2048 only, as adb.
 *
 * Only verification happens here: a public operation, so timing reveals nothing secret.  The token is fresh for every
 * attempt and every connection, so a recorded signature cannot be replayed.  This proves who connects; it does not
 * encrypt the session (plain adb over TCP never does): use it on a LAN you trust against eavesdropping. */
#define _GNU_SOURCE
#include "adbd.h"

#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define KEY_BLOB (4 + 4 + RSA_BYTES + RSA_BYTES + 4)
#define MAX_KEYS 32


static struct rsa_key keys[MAX_KEYS];
static int nkeys;
static const char *keys_path;

static int b64_value(int ch)
{
    if (ch >= 'A' && ch <= 'Z') return ch - 'A';
    if (ch >= 'a' && ch <= 'z') return ch - 'a' + 26;
    if (ch >= '0' && ch <= '9') return ch - '0' + 52;
    if (ch == '+') return 62;
    if (ch == '/') return 63;
    return -1;
}

/* Decodes base64 up to the first character that is not base64 (or '='); returns the byte count or -1. */
size_t auth_b64_decode(const char *in, size_t inlen, uint8_t *out, size_t cap, int *ok)
{
    uint32_t acc = 0;
    int bits = 0;
    size_t n = 0;
    *ok = 1;
    for (size_t i = 0; i < inlen; i++) {
        int v = b64_value((unsigned char)in[i]);
        if (v < 0) {
            if (in[i] != '=') {
                *ok = in[i] == ' ' || in[i] == '\t' || in[i] == '\n' || in[i] == '\r' || in[i] == 0;
            }
            break;
        }
        acc = acc << 6 | (uint32_t)v;
        bits += 6;
        if (bits >= 8) {
            bits -= 8;
            if (n >= cap) {
                *ok = 0;
                return n;
            }
            out[n++] = (uint8_t)(acc >> bits);
        }
    }
    return n;
}

static uint32_t rd32le(const uint8_t *p)
{
    return (uint32_t)p[0] | (uint32_t)p[1] << 8 | (uint32_t)p[2] << 16 | (uint32_t)p[3] << 24;
}

/* One line of an adb_keys file -> key; 0 or -1 (not a usable key) */
int auth_parse_key(const char *line, size_t len, struct rsa_key *k)
{
    uint8_t blob[KEY_BLOB + 8];
    int ok;
    size_t n;

    while (len && (*line == ' ' || *line == '\t')) {
        line++;
        len--;
    }
    n = auth_b64_decode(line, len, blob, sizeof(blob), &ok);
    if (!ok || n != KEY_BLOB || rd32le(blob) != RSA_WORDS)
        return -1;
    memset(k, 0, sizeof(*k));
    k->n0inv = rd32le(blob + 4);
    for (int i = 0; i < RSA_WORDS; i++) {
        k->n[i] = rd32le(blob + 8 + 4 * i);
        k->rr[i] = rd32le(blob + 8 + RSA_BYTES + 4 * i);
    }
    k->e = rd32le(blob + 8 + 2 * RSA_BYTES);
    if (k->e != 3 && k->e != 65537)
        return -1;
    /* n must be odd (n0inv exists) and n0inv must be what it claims: n[0] * n0inv == -1 mod 2^32 */
    if (!(k->n[0] & 1) || (uint32_t)(k->n[0] * k->n0inv) != 0xffffffffu)
        return -1;
    {
        const char *sp = memchr(line, ' ', len);
        if (sp) {
            size_t c = len - (size_t)(sp + 1 - line);
            while (c && (sp[c] == '\n' || sp[c] == '\r'))
                c--;
            snprintf(k->comment, sizeof(k->comment), "%.*s", (int)c, sp + 1);
        }
    }
    return 0;
}

/* a >= b */
static int ge(const uint32_t *a, const uint32_t *b)
{
    for (int i = RSA_WORDS - 1; i >= 0; i--)
        if (a[i] != b[i])
            return a[i] > b[i];
    return 1;
}

static void sub_n(uint32_t *a, const uint32_t *n)
{
    uint64_t borrow = 0;
    for (int i = 0; i < RSA_WORDS; i++) {
        uint64_t d = (uint64_t)a[i] - n[i] - borrow;
        a[i] = (uint32_t)d;
        borrow = d >> 63;
    }
}

/* Montgomery product: out = a * b / 2^2048 mod n (word-serial, operands < n). */
static void mont_mul(const struct rsa_key *k, uint32_t *out, const uint32_t *a, const uint32_t *b)
{
    uint32_t t[RSA_WORDS + 2] = { 0 };
    for (int i = 0; i < RSA_WORDS; i++) {
        uint64_t carry = 0, s;
        uint32_t m;
        for (int j = 0; j < RSA_WORDS; j++) {
            s = (uint64_t)t[j] + (uint64_t)a[j] * b[i] + carry;
            t[j] = (uint32_t)s;
            carry = s >> 32;
        }
        s = (uint64_t)t[RSA_WORDS] + carry;
        t[RSA_WORDS] = (uint32_t)s;
        t[RSA_WORDS + 1] = (uint32_t)(s >> 32);
        /* add m*n so that the lowest word becomes zero, then drop that word */
        m = t[0] * k->n0inv;
        carry = ((uint64_t)t[0] + (uint64_t)m * k->n[0]) >> 32;
        for (int j = 1; j < RSA_WORDS; j++) {
            s = (uint64_t)t[j] + (uint64_t)m * k->n[j] + carry;
            t[j - 1] = (uint32_t)s;
            carry = s >> 32;
        }
        s = (uint64_t)t[RSA_WORDS] + carry;
        t[RSA_WORDS - 1] = (uint32_t)s;
        t[RSA_WORDS] = t[RSA_WORDS + 1] + (uint32_t)(s >> 32);
        t[RSA_WORDS + 1] = 0;
    }
    if (t[RSA_WORDS] || ge(t, k->n))
        sub_n(t, k->n);
    memcpy(out, t, RSA_BYTES);
}

/* The message a PKCS#1 v1.5 signature over a SHA-1 "digest" must open to: 00 01 FF.. 00 DigestInfo(SHA-1) token */
static void expected_em(const uint8_t token[AUTH_TOKEN_LEN], uint8_t em[RSA_BYTES])
{
    static const uint8_t sha1_info[] = { 0x30, 0x21, 0x30, 0x09, 0x06, 0x05, 0x2b, 0x0e, 0x03, 0x02, 0x1a, 0x05, 0x00, 0x04, 0x14 };
    size_t ps = RSA_BYTES - 3 - sizeof(sha1_info) - AUTH_TOKEN_LEN;
    em[0] = 0;
    em[1] = 1;
    memset(em + 2, 0xff, ps);
    em[2 + ps] = 0;
    memcpy(em + 3 + ps, sha1_info, sizeof(sha1_info));
    memcpy(em + RSA_BYTES - AUTH_TOKEN_LEN, token, AUTH_TOKEN_LEN);
}

int auth_verify(const struct rsa_key *k, const uint8_t token[AUTH_TOKEN_LEN], const uint8_t *sig, size_t siglen)
{
    uint32_t a[RSA_WORDS], ar[RSA_WORDS], x[RSA_WORDS];
    uint8_t em[RSA_BYTES], got[RSA_BYTES];
    int diff = 0;

    if (siglen != RSA_BYTES)
        return 0;
    /* the signature is big endian */
    for (int i = 0; i < RSA_WORDS; i++) {
        const uint8_t *p = sig + RSA_BYTES - 4 * (i + 1);
        a[i] = (uint32_t)p[0] << 24 | (uint32_t)p[1] << 16 | (uint32_t)p[2] << 8 | p[3];
    }
    if (ge(a, k->n))
        return 0;
    mont_mul(k, ar, a, k->rr); /* a * R */
    memcpy(x, ar, sizeof(x));
    if (k->e == 65537) {
        for (int i = 0; i < 16; i++)
            mont_mul(k, x, x, x); /* a^(2^16) * R */
    } else {
        mont_mul(k, x, x, x); /* a^2 * R */
    }
    mont_mul(k, x, x, a); /* a^e */
    for (int i = 0; i < RSA_WORDS; i++) {
        uint8_t *p = got + RSA_BYTES - 4 * (i + 1);
        p[0] = (uint8_t)(x[i] >> 24);
        p[1] = (uint8_t)(x[i] >> 16);
        p[2] = (uint8_t)(x[i] >> 8);
        p[3] = (uint8_t)x[i];
    }
    expected_em(token, em);
    for (int i = 0; i < RSA_BYTES; i++)
        diff |= em[i] ^ got[i];
    return diff == 0;
}

void auth_use_file(const char *path)
{
    keys_path = path;
}

int auth_wanted(void)
{
    return keys_path != NULL;
}

int auth_key_count(void)
{
    return nkeys;
}

/* (Re)reads the keys file.  A file that cannot be read leaves no key: every host is refused, none let in. */
void auth_reload(void)
{
    FILE *f;
    char line[4096];
    int bad = 0;

    if (!keys_path)
        return;
    nkeys = 0;
    f = fopen(keys_path, "re");
    if (!f) {
        logmsg(LOG_ERR, "auth: %s: %s; no host can connect over tcp until it is there (SIGHUP reads it again)", keys_path, strerror(errno));
        return;
    }
    while (fgets(line, sizeof(line), f)) {
        size_t len = strlen(line);
        if (len < 2 || line[0] == '#')
            continue;
        if (nkeys >= MAX_KEYS) {
            logmsg(LOG_ERR, "auth: %s: more than %d keys, the rest is ignored", keys_path, MAX_KEYS);
            break;
        }
        if (auth_parse_key(line, len, &keys[nkeys]) == 0)
            nkeys++;
        else
            bad++;
    }
    fclose(f);
    logmsg(LOG_INFO, "auth: %d key(s) from %s%s", nkeys, keys_path, bad ? " (some lines were not adb RSA-2048 public keys)" : "");
}

/* index of the key the signature verifies with, or -1 */
int auth_check(const uint8_t token[AUTH_TOKEN_LEN], const uint8_t *sig, size_t siglen)
{
    for (int i = 0; i < nkeys; i++)
        if (auth_verify(&keys[i], token, sig, siglen))
            return i;
    return -1;
}

const char *auth_key_comment(int i)
{
    return i >= 0 && i < nkeys ? keys[i].comment : "?";
}

int auth_new_token(uint8_t token[AUTH_TOKEN_LEN])
{
    int fd = open("/dev/urandom", O_RDONLY | O_CLOEXEC);
    int r = -1;
    if (fd >= 0) {
        r = read_full(fd, token, AUTH_TOKEN_LEN);
        close(fd);
    }
    if (r < 0)
        logmsg(LOG_ERR, "auth: /dev/urandom: %s; the host is refused", strerror(errno));
    return r;
}

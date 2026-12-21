// gss_OID_desc is packed to 12 bytes on x86_64 and 16 bytes long on arm64 (gssapi.h, #pragma pack(2) on x86 only). An
// OID built by arm64 code has to reach the x86_64 GSS library in the packed form, and one the library exports, packed
// already, unchanged (sshd-auth: signal 11 in gss_test_oid_set_member on every connection).
// Build: clang -target arm64-apple-macos14 -O1 tests/gss_oid_test.c -framework GSS -o got
//        (Linux: -isysroot $SDK -fuse-ld=lld -w)
// Expected output: tests/gss_oid_test.expected
#include <stdio.h>
#include <string.h>

// declared here, not from GSS/GSS.h, so that the test needs no framework headers
typedef struct { unsigned length; void *elements; } oid_t;
typedef struct { unsigned long length; void *value; } buf_t;
unsigned gss_create_empty_oid_set(unsigned *, void **);
unsigned gss_add_oid_set_member(unsigned *, const oid_t *, void **);
unsigned gss_test_oid_set_member(unsigned *, const oid_t *, void *, int *);
unsigned gss_release_oid_set(unsigned *, void **);
unsigned gss_import_name(unsigned *, buf_t *, const oid_t *, void **);
unsigned gss_release_name(unsigned *, void **);
int gss_oid_equal(const oid_t *, const oid_t *);
extern oid_t __gss_c_nt_hostbased_service_oid_desc;

static oid_t krb5 = {9, "\x2a\x86\x48\x86\xf7\x12\x01\x02\x02"};
static oid_t spnego = {6, "\x2b\x06\x01\x05\x05\x02"};
static char hostbased[] = "\x2a\x86\x48\x86\xf7\x12\x01\x02\x01\x04";

int main(void) {
    unsigned min, r;
    void *set = NULL, *name = NULL;
    int present = -1;
    gss_create_empty_oid_set(&min, &set);
    r = gss_add_oid_set_member(&min, &krb5, &set);
    printf("add krb5: %u\n", r);
    r = gss_test_oid_set_member(&min, &krb5, set, &present);
    printf("krb5 in the set: %u %d\n", r, present);
    r = gss_test_oid_set_member(&min, &spnego, set, &present);
    printf("spnego in the set: %u %d\n", r, present);

    // on the stack, with garbage in the padding
    oid_t own;
    memset(&own, 0xa5, sizeof own);
    own.length = 9;
    own.elements = krb5.elements;
    r = gss_test_oid_set_member(&min, &own, set, &present);
    printf("krb5 from the stack: %u %d\n", r, present);
    gss_release_oid_set(&min, &set);

    // the library's own OID against ours with the same bytes, then both as a name type
    own.length = 10;
    own.elements = hostbased;
    const oid_t *lib = &__gss_c_nt_hostbased_service_oid_desc;
    printf("library's = ours: %d, = krb5: %d\n", gss_oid_equal(lib, &own) != 0, gss_oid_equal(lib, &krb5) != 0);
    buf_t b = {14, "host@localhost"};
    const oid_t *types[] = {&own, lib};
    for (int i = 0; i < 2; i++) {
        r = gss_import_name(&min, &b, types[i], &name);
        printf("import name, %s type: %u %d\n", i ? "library's" : "our", r, name != NULL);
        gss_release_name(&min, &name);
    }
    return 0;
}

// difftest: flags="-O1 -framework GSS -framework Kerberos -w" known="E7:oid sets and krb5 structs of the library are not converted"
// E7: OID sets a program walks and builds itself, OIDs the library returns, and krb5 structs, all packed on x86_64.
#include <GSS/GSS.h>
#include <Kerberos/krb5.h>
#include <stdio.h>
#include <string.h>
static void oid(const char *w, gss_OID o) { printf("%s %u:", w, o ? o->length : 0); for (unsigned i = 0; o && i < o->length && i < 32; i++) printf(" %02x", ((unsigned char *)o->elements)[i]); puts(""); }
int main(void) {
  setvbuf(stdout, 0, _IONBF, 0);
  OM_uint32 mi; gss_OID_set s = 0; printf("mechs %x\n", gss_indicate_mechs(&mi, &s)); printf("%d\n", s && s->count > 0 && s->count < 50);
  int has = 0; for (size_t i = 0; s && i < s->count && i < 50; i++) if (s->elements[i].length == 9 && !memcmp(s->elements[i].elements, "\x2a\x86\x48\x86\xf7\x12\x01\x02\x02", 9)) has = 1;
  printf("krb5 there %d\n", has); gss_release_oid_set(&mi, &s);
  gss_OID_set own = 0; gss_create_empty_oid_set(&mi, &own); gss_add_oid_set_member(&mi, GSS_KRB5_MECHANISM, &own); gss_add_oid_set_member(&mi, GSS_SPNEGO_MECHANISM, &own);
  printf("own %zu\n", own->count); for (size_t i = 0; i < own->count && i < 4; i++) oid("member", &own->elements[i]);
  gss_OID_desc d[2] = {{4, "abcd"}, {2, "xy"}}; gss_OID_set_desc mine = {2, d}; int p = -1; gss_test_oid_set_member(&mi, &d[1], &mine, &p); printf("mine has it %d\n", p);
  oid("user name", GSS_C_NT_USER_NAME); oid("hostbased", GSS_C_NT_HOSTBASED_SERVICE);
  gss_name_t nm = 0; gss_buffer_desc b = {4, "user"}; printf("import %x\n", gss_import_name(&mi, &b, GSS_C_NT_USER_NAME, &nm)); gss_buffer_desc o = {0, 0}; gss_OID t = 0;
  printf("display %x", gss_display_name(&mi, nm, &o, &t)); printf(" [%.*s]\n", (int)o.length, (char *)o.value); oid("type", t);
  gss_buffer_desc st = GSS_C_EMPTY_BUFFER; gss_oid_to_str(&mi, GSS_KRB5_MECHANISM, &st); printf("str [%.*s]\n", (int)st.length, (char *)st.value);
  krb5_context c = 0; printf("ctx %d\n", krb5_init_context(&c)); krb5_principal pr = 0; printf("parse %d\n", krb5_parse_name(c, "alice/admin@EXAMPLE.ORG", &pr));
  if (pr) { char *n = 0; krb5_unparse_name(c, pr, &n); printf("%s type %d realm %.*s comps %d\n", n, krb5_princ_type(c, pr), krb5_princ_realm(c, pr)->length, krb5_princ_realm(c, pr)->data, krb5_princ_size(c, pr)); printf("comp0 %.*s\n", krb5_princ_component(c, pr, 0)->length, krb5_princ_component(c, pr, 0)->data); }
  krb5_data in = {0, 5, "hello"}, *cp = 0; printf("copy %d", krb5_copy_data(c, &in, &cp)); printf(" %.*s\n", cp ? cp->length : 0, cp ? cp->data : "");
}

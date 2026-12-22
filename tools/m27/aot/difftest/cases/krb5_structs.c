// difftest: flags="-O1 -framework GSS -framework Kerberos -w" known="E7:krb5 structs and the OIDs GSS exports (their fields, read by the program) are not converted"
#include <GSS/GSS.h>
#include <Kerberos/krb5.h>
#include <stdio.h>
#include <string.h>
static void oid(const char *w, gss_OID o) { printf("%s %u:", w, o ? o->length : 0); for (unsigned i = 0; o && i < o->length && i < 32; i++) printf(" %02x", ((unsigned char *)o->elements)[i]); puts(""); }
int main(void) {
  setvbuf(stdout, 0, _IONBF, 0);
  krb5_context c = 0; printf("ctx %d\n", krb5_init_context(&c)); krb5_principal pr = 0; printf("parse %d\n", krb5_parse_name(c, "alice/admin@EXAMPLE.ORG", &pr));
  if (pr) { char *n = 0; krb5_unparse_name(c, pr, &n); printf("%s type %d realm %.*s comps %d\n", n, krb5_princ_type(c, pr), krb5_princ_realm(c, pr)->length, krb5_princ_realm(c, pr)->data, krb5_princ_size(c, pr)); printf("comp0 %.*s\n", krb5_princ_component(c, pr, 0)->length, krb5_princ_component(c, pr, 0)->data); }
  krb5_data in = {0, 5, "hello"}, *cp = 0; printf("copy %d", krb5_copy_data(c, &in, &cp)); printf(" %.*s\n", cp ? cp->length : 0, cp ? cp->data : "");
  oid("user name", GSS_C_NT_USER_NAME); oid("hostbased", GSS_C_NT_HOSTBASED_SERVICE);
}

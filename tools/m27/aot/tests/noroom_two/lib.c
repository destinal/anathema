/* A translated image as far as the real rt/aot_rt.c makes one, with one entry without room, at 0x100. */
#include "aot_rt.c"
#undef sigset_t
void aot_eh_init(void) {}
int sysctlbyname(const char *n, void *o, size_t *ol, void *nw, size_t nl) { return -1; }
/* what m27aot writes for each program; the runtime reads the header's filetype here */
char __aot_img[32] = "\xcf\xfa\xed\xfe\x07\0\0\x01\x03\0\0\0\x08"; /* mach_header_64, MH_BUNDLE */
const char aot_name[] = "noroom_two";
const aot_fent aot_ftab[1];
const u64 aot_nftab, aot_code_lo, aot_code_hi, aot_v8_lo, aot_v8_hi, aot_tlv_sect[2];
const u8 aot_stubs_lo[16], aot_stubs_hi[1];
const aot_noroom_ent aot_noroom[1] = {{0x100, 5}};
const u32 aot_nnoroom = 1;
const char *const aot_icsig_names[1];
csig_cache aot_icsig_cc[1];
const unsigned aot_nicsig;
/* aot_x86.s; nothing here gets to them */
void aot_enter(void) {}
void aot_enter_typed(void) {}


/* the signal handler `h` hears that x86 code ran into this image's entry: does it go on in the entry's stub? */
int trap(void (*h)(int, siginfo_t *, void *)) {
    ucontext_t uc;
    __typeof__(*uc.uc_mcontext) mc;
    memset(&uc, 0, sizeof uc), memset(&mc, 0, sizeof mc);
    uc.uc_mcontext = &mc;
    mc.__ss.__rip = IMG(0x100);
    h(SIGILL, 0, &uc);
    return mc.__ss.__rip == (u64)aot_stubs_lo + 5;
}

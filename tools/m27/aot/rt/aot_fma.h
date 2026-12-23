/* The way out of a unit's FMA3 body when a fused operation gave a NaN: the same again with fma(), since the instruction
 * picks another NaN. Included by aot_rt.c and by tests/fused, which runs it on Linux.
 *
 * aot_nan(abc, lanes): a, b and c (16 bytes each) at abc, a * b + c over a; lanes: how many, + 8 for doubles. It leaves
 * every register as it was (Cranelift's preserve_all): a plain call would make the loop around it keep all its vectors
 * in memory, NaN or not. The unit has only written 128-bit registers, so there are no upper halves to keep. */
#ifdef __APPLE__
#define AOT_SYM "_"
#else
#define AOT_SYM ""
#endif
__attribute__((used)) void aot_nan_again(void *abc, u32 lanes) {
    float f[3][4];
    double d[3][2];
    memcpy(f, abc, sizeof f);
    memcpy(d, abc, sizeof d);
    if (lanes & 8) {
        for (u32 i = 0; i < (lanes & 7); i++) d[0][i] = aot_fma_call(d[0][i], d[1][i], d[2][i]);
        memcpy(abc, d, 16);
    } else {
        for (u32 i = 0; i < lanes; i++) f[0][i] = aot_fmaf_call(f[0][i], f[1][i], f[2][i]);
        memcpy(abc, f, 16);
    }
}
#define AOT_XMM(op) \
    op(0, 0) op(1, 16) op(2, 32) op(3, 48) op(4, 64) op(5, 80) op(6, 96) op(7, 112) op(8, 128) op(9, 144) op(10, 160) op(11, 176) \
    op(12, 192) op(13, 208) op(14, 224) op(15, 240)
#define AOT_PUT(r, o) "movups %xmm" #r ", " #o "(%rsp)\n\t"
#define AOT_GET(r, o) "movups " #o "(%rsp), %xmm" #r "\n\t"
__attribute__((naked)) void aot_nan(void *abc, u32 lanes) {
    __asm__("pushq %rax\n\tpushq %rcx\n\tpushq %rdx\n\tpushq %rsi\n\tpushq %rdi\n\tpushq %r8\n\tpushq %r9\n\tpushq %r10\n\tpushq %r11\n\t"
            "subq $256, %rsp\n\t" AOT_XMM(AOT_PUT)
            "call " AOT_SYM "aot_nan_again\n\t" AOT_XMM(AOT_GET)
            "addq $256, %rsp\n\t"
            "popq %r11\n\tpopq %r10\n\tpopq %r9\n\tpopq %r8\n\tpopq %rdi\n\tpopq %rsi\n\tpopq %rdx\n\tpopq %rcx\n\tpopq %rax\n\tretq");
}

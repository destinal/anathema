// Converts Swift values between the arm64 and the x86_64 layout, driven by type metadata.
//
// Swift stores "no value" cases (nested nil, empty enum cases) in bit patterns the payload can't hold. Those patterns
// (extra inhabitants, spare bits) are ABI and differ: extra inhabitant #k of a reference is k on arm64 and k << 1 on
// x86_64, and a heap pointer has spare bits f0..07 on arm64 and ff..07 on x86_64 (SwiftShims System.h, IRGen
// GenEnum.cpp, runtime Enum.cpp; Swift 6.4). Everything else about a value is the same on both.
//
// Not hooked into the runtime yet. A layout this file doesn't know exactly is refused and counted, never guessed.
#ifndef AOT_SWLAYOUT_H
#define AOT_SWLAYOUT_H
#include <stddef.h>
#include <stdint.h>

enum { SWL_ARM, SWL_X86 };                    // a side: who reads the bytes
enum { SWL_SAME, SWL_CONVERTED, SWL_REFUSED }; // results

// Why a type or value was refused.
enum {
    SWL_OK,
    SWL_NO_FIELDS,   // no field descriptor (reflection stripped)
    SWL_NO_TYPE,     // the runtime can't name a field's type
    SWL_KIND,        // a metadata kind or builtin this file doesn't know
    SWL_SIZE,        // the two layouts have different sizes
    SWL_WITNESS,     // our layout disagrees with the type's value witness table
    SWL_SPARE,       // spare bits of a payload aren't known
    SWL_HEAP,        // values that would need converting sit behind a pointer (array buffer, box)
    SWL_OWNER,       // it matters whether the type is frozen, and nobody knows
    SWL_MIXED,       // the program's witnesses and native code read the same word by different rules: no bytes suit both
    SWL_VALUE,       // the bytes aren't a valid value of the type
    SWL_DEEP,        // nesting limit
    SWL_NREASON
};

// Who knows a nominal type's layout. arm64 code uses its own rules only for layouts its compiler could see.
enum {
    SWL_FROZEN,      // both compilers know it: arm64 rules on one side, x86_64 rules on the other
    SWL_RESILIENT,   // only its own (native) module knows it: x86_64 rules on both sides
    SWL_PROGRAM,     // the translated program's own type: native code asks its value witnesses, which are arm64 code, so arm64
                     // rules on both sides (its fields follow their own types, see through_program). The witnesses are
                     // tried, because those of generic types may follow either side.
    SWL_UNKNOWN
};

typedef struct swl_type swl_type;

typedef struct {
    // swift_getTypeByMangledNameInContext
    const void *(*type_by_name)(const char *name, size_t len, const void *context, const void *const *args);
    // SWL_FROZEN... for a nominal type or class descriptor; NULL: everything is frozen
    int (*owner)(const void *descriptor);
    // metadata of Builtin.NativeObject, UnknownObject, BridgeObject, RawPointer ($sBoN, $sBON, $sBbN, $sBpN)
    const void *native_object, *unknown_object, *bridge_object, *raw_pointer;
    // 0: leave the inside of the program's own types alone, because their witnesses (translated arm64 code) copy and
    // destroy them. 1: convert it too, for a temporary copy that native code only looks at field by field.
    int through_program;
    uint64_t refused[SWL_NREASON];  // types and values refused, by reason
} swl_env;

// The layout of a type (from its metadata, cached for good). Never NULL.
const swl_type *swl_type_of(swl_env *e, const void *metadata);

// Is conversion never needed for this type? (The per-type cache a caller should keep.)
int swl_is_same(const swl_type *t);
int swl_reason(const swl_type *t);
size_t swl_size(const swl_type *t);

// Rewrite the value at v from one side's layout to the other, in place. On SWL_REFUSED the bytes are untouched.
int swl_convert(swl_env *e, const swl_type *t, void *v, int from, int to);
// The same, into dst (a bitwise copy: no reference is retained).
int swl_convert_copy(swl_env *e, const swl_type *t, void *dst, const void *src, int from, int to);

// For tests: a layout as text and back, "(o 0 (opt 1 (heap)))" style. swl_parse advances *s.
size_t swl_print(const swl_type *t, char *out, size_t cap);
const swl_type *swl_parse(swl_env *e, const char **s);
// For tests: ors 0xff into mask for every byte of v that carries meaning (padding and unused buffers don't).
void swl_defined(swl_env *e, const swl_type *t, const void *v, int side, uint8_t *mask);
#endif

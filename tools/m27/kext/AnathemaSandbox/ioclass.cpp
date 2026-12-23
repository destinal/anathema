/* AnathemaSandbox: the two things iokit.h needs C++ for. The objects are the kernel's own, alive for the hook. */
#include <libkern/c++/OSObject.h>
#include <libkern/c++/OSMetaClass.h>
#include <libkern/c++/OSDictionary.h>
#include <libkern/c++/OSSymbol.h>
#include <libkern/c++/OSCollectionIterator.h>

/* the names of o's class and its superclasses, its own first; how many (at most max) */
extern "C" int anx_io_classes(void *o, const char **out, int max) {
    int n = 0;
    for (const OSMetaClass *m = o ? ((OSObject *)o)->getMetaClass() : 0; m && n < max; m = m->getSuperClass()) out[n++] = m->getClassName();
    return n;
}
/* each(cx, key) for every key of dictionary o, until it is not 0; -1: o is no dictionary (or no memory) */
extern "C" int anx_io_keys(void *o, int (*each)(void *, const char *), void *cx) {
    OSDictionary *d = OSDynamicCast(OSDictionary, (OSObject *)o);
    OSCollectionIterator *i = d ? OSCollectionIterator::withCollection(d) : 0;
    if (!i) return -1;
    int e = 0;
    while (OSObject *k = e ? 0 : i->getNextObject()) {
        const OSSymbol *s = OSDynamicCast(OSSymbol, k);
        if (s) e = each(cx, s->getCStringNoCopy());
    }
    i->release();
    return e;
}

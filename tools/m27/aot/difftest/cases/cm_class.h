/* CoreMedia's class tables. The layout is that of WebKit's CMBaseObjectSPI.h (BSD licence); the type of the version field
 * is the SDK's own (CMBase.h): 4 bytes on x86_64, 8 on arm64, with pack(4) in both. */
#include <CoreMedia/CMBase.h>
#include <CoreFoundation/CoreFoundation.h>

typedef struct OpaqueCMBaseObject *CMBaseObjectRef;
typedef struct OpaqueCMBaseClass *CMBaseClassID;
#pragma pack(push, 4)
typedef struct {
    CMBaseClassVersion version;
    size_t derivedStorageSize;
    Boolean (*equal)(CMBaseObjectRef, CMBaseObjectRef);
    OSStatus (*invalidate)(CMBaseObjectRef);
    void (*finalize)(CMBaseObjectRef);
    CFStringRef (*copyDebugDescription)(CMBaseObjectRef);
    OSStatus (*copyProperty)(CMBaseObjectRef, CFStringRef, CFAllocatorRef, void *);
    OSStatus (*setProperty)(CMBaseObjectRef, CFStringRef, CFTypeRef);
    OSStatus (*notificationBarrier)(CMBaseObjectRef);
    const void *protocolTable;
} CMBaseClass;
#pragma pack(pop)
typedef struct {
    const void *reserved;
    const CMBaseClass *baseClass;
} CMBaseVTable;
/* a derived class as MediaToolbox's plug-in classes are: `unsigned long version`, natural alignment */
typedef struct {
    unsigned long version;
    int (*work)(CMBaseObjectRef, int);
} WorkClass;
typedef struct {
    CMBaseVTable base;
    const WorkClass *work;
} WorkVTable;
OSStatus CMDerivedObjectCreate(CFAllocatorRef, const CMBaseVTable *, CMBaseClassID, CMBaseObjectRef *);
void *CMBaseObjectGetDerivedStorage(CMBaseObjectRef);
const CMBaseVTable *CMBaseObjectGetVTable(CMBaseObjectRef);
CMBaseClassID MTPluginTrackReaderGetClassID(void);

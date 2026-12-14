// anathema-vdagent: the guest end of QEMU's qemu-vdagent channel, for macOS VMs. Mouse only for now.
//
// QEMU (-chardev qemu-vdagent,id=vda,mouse=on with a virtserialport named com.redhat.spice.0) sends the host
// pointer as (x, y) in the pixels of the window it is over, the buttons, and that window's display index. A tablet
// cannot do that: macOS maps an absolute HID pointer onto the main display only, so a second display was out of
// reach. This agent finds the display for the index (the one whose EDID serial is "AN" + index: AnathemaFB's
// virtio-gpu backend sets that), places the point in that display's bounds, so the arrangement in System Settings
// is followed, and reports it through a virtual absolute HID pointer scaled over the whole desktop.
//
// Why a virtual HID device and not CGEventPost or CGWarpMouseCursorPosition: posted events need accessibility
// approval, which tccd cannot give on our systems yet, and a warp moves WindowServer's cursor but not the HID
// system's, so HID clicks landed elsewhere; both also cost WindowServer round trips on every event. A HID report
// is one call, and macOS makes real move, drag and click events from it.
//
// Wire format (spice-protocol vd_agent.h): a chunk header {u32 port; u32 size} and then a message {u32 protocol (1);
// u32 type; u64 opaque; u32 size; data}, all little-endian. QEMU asks for the agent's capabilities when the port
// opens; the agent also announces its own first, in case that open was not seen.
//
// usage: anathema-vdagent [-v] [PORT]    (default /dev/cu.com.redhat.spice.0). Creating the HID device needs the
// com.apple.developer.hid.virtual.device entitlement.
#include <CoreGraphics/CoreGraphics.h>
#include <IOKit/hid/IOHIDKeys.h>
#include <IOKit/hidsystem/IOHIDUserDevice.h>
#include <dispatch/dispatch.h>
#include <errno.h>
#include <fcntl.h>
#include <mach/mach_time.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/ioctl.h>
#include <termios.h>
#include <time.h>
#include <unistd.h>

enum { VDP_CLIENT_PORT = 1, VD_AGENT_PROTOCOL = 1 };
enum { MSG_MOUSE_STATE = 1, MSG_ANNOUNCE_CAPABILITIES = 6 };
enum { CAP_MOUSE_STATE = 0 };
enum { BTN_L = 1 << 1, BTN_M = 1 << 2, BTN_R = 1 << 3, BTN_UP = 1 << 4, BTN_DOWN = 1 << 5 };
enum { ABS_MAX = 32767 };

#pragma pack(push, 1)
struct Chunk { uint32_t port, size; };
struct Msg { uint32_t protocol, type; uint64_t opaque; uint32_t size; };
struct MouseState { uint32_t x, y, buttons; uint8_t display; };
struct Report { uint8_t buttons; uint16_t x, y; int8_t wheel; };
#pragma pack(pop)

static int verbose;

// buttons 1-3, X and Y absolute 0..32767, a relative wheel
static const uint8_t kPointerDescriptor[] = {
	0x05, 0x01, 0x09, 0x02, 0xa1, 0x01, 0x09, 0x01, 0xa1, 0x00,
	0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00, 0x25, 0x01, 0x95, 0x03, 0x75, 0x01, 0x81, 0x02,
	0x95, 0x01, 0x75, 0x05, 0x81, 0x03,
	0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x16, 0x00, 0x00, 0x26, 0xff, 0x7f, 0x75, 0x10, 0x95, 0x02, 0x81, 0x02,
	0x09, 0x38, 0x15, 0x81, 0x25, 0x7f, 0x75, 0x08, 0x95, 0x01, 0x81, 0x06,
	0xc0, 0xc0,
};
static IOHIDUserDeviceRef hid;

static void dictNum(CFMutableDictionaryRef d, CFStringRef k, int v)
{
	CFNumberRef n = CFNumberCreate(NULL, kCFNumberIntType, &v);
	CFDictionarySetValue(d, k, n);
	CFRelease(n);
}

static int hidCreate(void)
{
	CFMutableDictionaryRef p = CFDictionaryCreateMutable(NULL, 0, &kCFTypeDictionaryKeyCallBacks,
	                                                     &kCFTypeDictionaryValueCallBacks);
	CFDataRef desc = CFDataCreate(NULL, kPointerDescriptor, sizeof kPointerDescriptor);
	CFDictionarySetValue(p, CFSTR(kIOHIDReportDescriptorKey), desc);
	CFRelease(desc);
	dictNum(p, CFSTR(kIOHIDVendorIDKey), 0x1af4);
	dictNum(p, CFSTR(kIOHIDProductIDKey), 0x7664);
	CFDictionarySetValue(p, CFSTR(kIOHIDProductKey), CFSTR("Anathema vdagent pointer"));
	CFDictionarySetValue(p, CFSTR(kIOHIDTransportKey), CFSTR("Virtual"));
	CFDictionarySetValue(p, CFSTR("HIDDefaultBehavior"), CFSTR(""));   // without it no event driver drives the device here
	hid = IOHIDUserDeviceCreateWithProperties(NULL, p, 0);
	CFRelease(p);
	if (!hid) return -1;
	IOHIDUserDeviceSetDispatchQueue(hid, dispatch_queue_create("vdagent.hid", NULL));
	IOHIDUserDeviceActivate(hid);
	return 0;
}

// the displays, refreshed at most every two seconds: looking them up costs WindowServer round trips
static struct { CGDirectDisplayID id; CGRect bounds; double sx, sy; } disp[16];
static uint32_t ndisp;
static CGRect desk;
static uint64_t dispAt;

static uint64_t nowMS(void)
{
	struct timespec t;
	clock_gettime(CLOCK_MONOTONIC, &t);
	return (uint64_t)t.tv_sec * 1000 + (uint64_t)t.tv_nsec / 1000000;
}

static void displaysRefresh(void)
{
	uint64_t now = nowMS();
	if (ndisp && now - dispAt < 2000) return;
	dispAt = now;
	CGDirectDisplayID ids[16];
	uint32_t n = 0;
	if (CGGetActiveDisplayList(16, ids, &n) != kCGErrorSuccess) n = 0;
	desk = CGRectNull;
	for (uint32_t i = 0; i < n; i++) {
		disp[i].id = ids[i];
		disp[i].bounds = CGDisplayBounds(ids[i]);
		CGDisplayModeRef m = CGDisplayCopyDisplayMode(ids[i]);
		double pw = m ? (double)CGDisplayModeGetPixelWidth(m) : 0, ph = m ? (double)CGDisplayModeGetPixelHeight(m) : 0;
		if (m) CGDisplayModeRelease(m);
		disp[i].sx = pw > 0 ? disp[i].bounds.size.width / pw : 1;
		disp[i].sy = ph > 0 ? disp[i].bounds.size.height / ph : 1;
		desk = CGRectUnion(desk, disp[i].bounds);
	}
	ndisp = n;
}

// QEMU's display index: AnathemaFB's EDID serial first, else the order macOS lists displays in
static int displayFor(uint8_t index)
{
	for (uint32_t i = 0; i < ndisp; i++)
		if (CGDisplaySerialNumber(disp[i].id) == (0x414e0000u | index)) return (int)i;
	return index < ndisp ? index : 0;
}

static uint16_t axis(double v, double origin, double size)
{
	double t = size > 1 ? (v - origin) / (size - 1) : 0;
	return (uint16_t)(t <= 0 ? 0 : t >= 1 ? ABS_MAX : t * ABS_MAX + 0.5);
}

static void mouse(const struct MouseState *m)
{
	static uint32_t prev;
	displaysRefresh();
	if (!ndisp) return;
	int i = displayFor(m->display);
	CGPoint at = { disp[i].bounds.origin.x + m->x * disp[i].sx, disp[i].bounds.origin.y + m->y * disp[i].sy };
	uint32_t now = m->buttons;
	struct Report r = {
		(uint8_t)(((now & BTN_L) ? 1 : 0) | ((now & BTN_R) ? 2 : 0) | ((now & BTN_M) ? 4 : 0)),
		axis(at.x, desk.origin.x, desk.size.width), axis(at.y, desk.origin.y, desk.size.height),
		(int8_t)(((now & ~prev) & BTN_UP) ? 1 : ((now & ~prev) & BTN_DOWN) ? -1 : 0),
	};
	if (verbose) fprintf(stderr, "anathema-vdagent: display %u -> %d %u,%u -> %.0f,%.0f -> %u,%u buttons %x\n",
	                     m->display, i, m->x, m->y, at.x, at.y, r.x, r.y, now);
	IOHIDUserDeviceHandleReportWithTimeStamp(hid, mach_absolute_time(), (const uint8_t *)&r, sizeof r);
	prev = now;
}

static int readFull(int fd, void *buf, size_t len)
{
	uint8_t *p = buf;
	while (len) {
		ssize_t n = read(fd, p, len);
		if (n > 0) { p += n; len -= (size_t)n; continue; }
		if (n < 0 && errno == EINTR) continue;
		if (n == 0) { usleep(20000); continue; }          // a serial line: no data yet is not end of file
		return -1;
	}
	return 0;
}

static int writeFull(int fd, const void *buf, size_t len)
{
	const uint8_t *p = buf;
	while (len) {
		ssize_t n = write(fd, p, len);
		if (n > 0) { p += n; len -= (size_t)n; continue; }
		if (n < 0 && errno == EINTR) continue;
		return -1;
	}
	return 0;
}

static int sendMsg(int fd, uint32_t type, const void *data, uint32_t size)
{
	struct Chunk c = { VDP_CLIENT_PORT, (uint32_t)sizeof(struct Msg) + size };
	struct Msg m = { VD_AGENT_PROTOCOL, type, 0, size };
	return writeFull(fd, &c, sizeof c) || writeFull(fd, &m, sizeof m) || (size && writeFull(fd, data, size)) ? -1 : 0;
}

static int sendCaps(int fd, uint32_t request)
{
	uint32_t caps[2] = { request, 1u << CAP_MOUSE_STATE };
	return sendMsg(fd, MSG_ANNOUNCE_CAPABILITIES, caps, sizeof caps);
}

int main(int argc, char **argv)
{
	const char *path = "/dev/cu.com.redhat.spice.0";
	for (int i = 1; i < argc; i++) {
		if (!strcmp(argv[i], "-v")) verbose = 1;
		else path = argv[i];
	}
	if (hidCreate()) {
		fprintf(stderr, "anathema-vdagent: cannot create the virtual HID pointer (no hid.virtual.device entitlement?)\n");
		return 1;
	}
	int fd = open(path, O_RDWR | O_NOCTTY);
	if (fd < 0) { fprintf(stderr, "anathema-vdagent: %s: %s\n", path, strerror(errno)); return 1; }
	struct termios t;
	if (tcgetattr(fd, &t) == 0) { cfmakeraw(&t); tcsetattr(fd, TCSANOW, &t); }
	if (sendCaps(fd, 1)) { fprintf(stderr, "anathema-vdagent: write: %s\n", strerror(errno)); return 1; }
	fprintf(stderr, "anathema-vdagent: on %s\n", path);
	static uint8_t body[1 << 16];
	uint32_t lastButtons = 0;
	for (;;) {
		struct Chunk c;
		if (readFull(fd, &c, sizeof c)) break;
		if (c.size < sizeof(struct Msg) || c.size > sizeof body) { fprintf(stderr, "anathema-vdagent: bad chunk %u\n", c.size); break; }
		if (readFull(fd, body, c.size)) break;
		struct Msg *m = (struct Msg *)body;
		const uint8_t *data = body + sizeof *m;
		if (m->size > c.size - sizeof *m) continue;            // a message split over chunks: not used by QEMU's mouse
		if (m->type == MSG_MOUSE_STATE && m->size >= sizeof(struct MouseState)) {
			const struct MouseState *ms = (const struct MouseState *)data;
			// a move with more input already waiting is stale: skip it so the pointer does not trail behind
			int waiting = 0;
			if (ms->buttons == lastButtons && ioctl(fd, FIONREAD, &waiting) == 0 &&
			    waiting >= (int)(sizeof c + sizeof *m + sizeof *ms))
				continue;
			lastButtons = ms->buttons;
			mouse(ms);
		} else if (m->type == MSG_ANNOUNCE_CAPABILITIES && m->size >= 4 && *(const uint32_t *)data)
			sendCaps(fd, 0);
	}
	fprintf(stderr, "anathema-vdagent: %s closed\n", path);
	return 1;
}

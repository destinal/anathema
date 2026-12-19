/* SPDX-License-Identifier: MIT */
/*
 * anv_disp.h: the display half of the plain-C interface between the kext (src/kext) and nvkm (glue/). Like anv.h it
 * includes no Linux and no Apple header. Milestone 1: find the outputs, read EDID, allocate a scan-out surface in
 * VRAM, light a head at a mode, flip it to another surface, turn it off, and report vblank and hot-plug.
 *
 * Calls come from a thread that can block. Callbacks run on an nvkm/shim worker thread (never in a primary
 * interrupt) and must not call back into anv_disp_* synchronously.
 */
#ifndef ANV_DISP_H
#define ANV_DISP_H
#include <stdint.h>
#include "anv.h"

#ifdef __cplusplus
extern "C" {
#endif

enum anv_output_type { ANV_OUT_UNKNOWN = 0, ANV_OUT_ANALOG, ANV_OUT_DVI, ANV_OUT_HDMI, ANV_OUT_DP, ANV_OUT_EDP };

/* One display output (an nvkm outp / DCB entry with its connector). Indices are stable for the device's life. */
struct anv_output {
	uint32_t index;
	uint32_t type;			/* enum anv_output_type */
	uint32_t heads;			/* bit n: head n can drive it */
	uint32_t connector;		/* connector index; outputs sharing one share it */
	int connected;			/* hot-plug detect state when last asked (-1 unknown) */
	char name[24];			/* e.g. "DP-1 (SOR0)" for logs */
};

/* Display timing, the same fields a framebuffer reports to macOS. */
struct anv_mode {
	uint32_t pclk_khz;
	uint16_t h_active, h_sync_start, h_sync_end, h_total;
	uint16_t v_active, v_sync_start, v_sync_end, v_total;
	uint8_t h_sync_pos, v_sync_pos;	/* 1: positive polarity */
	uint8_t interlaced;		/* always 0 in milestone 1 */
	uint32_t refresh_mhz;		/* millihertz, computed */
};

/* A scan-out surface: VRAM, linear (pitch), 32-bit XRGB8888 (format 0) or 30-bit (format 1), with a CPU mapping
 * through BAR1 (write-combined). */
struct anv_surface {
	uint32_t width, height, pitch, format;
	uint64_t size;
	uint64_t vram;			/* offset in VRAM */
	uint64_t cpu_phys;		/* CPU physical address of the BAR1 mapping (for IODeviceMemory) */
	void *cpu;			/* kernel virtual address of that mapping */
	void *priv;
};

int anv_disp_heads(struct anv_device *dev, uint32_t *count);
/* 0 on success; *count is the number of outputs, at most max are written. */
int anv_disp_outputs(struct anv_device *dev, struct anv_output *out, uint32_t max, uint32_t *count);
/* Hot-plug detect now: 1 connected, 0 not, negative errno. */
int anv_disp_detect(struct anv_device *dev, uint32_t output);
/* EDID over the output's I2C bus or DP AUX: up to max bytes (all blocks, 128 each), *len set. -ENODEV: nothing
 * answered. Checksums are verified per block; a bad block ends the read with what was good before it. */
int anv_disp_edid(struct anv_device *dev, uint32_t output, uint8_t *buf, uint32_t max, uint32_t *len);
/* Whether the output and the link can carry this mode (pixel clock, DP lanes/rate, TMDS limits). 0: yes. */
int anv_disp_mode_valid(struct anv_device *dev, uint32_t output, const struct anv_mode *mode);

int anv_disp_surface_alloc(struct anv_device *dev, uint32_t width, uint32_t height, uint32_t format,
			   struct anv_surface *out);
void anv_disp_surface_free(struct anv_device *dev, struct anv_surface *s);

/* Light head with output at mode, scanning out s. Includes the output's link set-up (DP link training, HDMI) and
 * waits for the update to complete. On failure the head is left off. */
int anv_disp_modeset(struct anv_device *dev, uint32_t head, uint32_t output, const struct anv_mode *mode,
		     const struct anv_surface *s);
/* Show another surface of the same size and format on a lit head, at the next vblank. Returns at once with a
 * sequence number; anv_disp_flip_done tells when the display engine has latched it. */
int anv_disp_flip(struct anv_device *dev, uint32_t head, const struct anv_surface *s, uint64_t *seq);
int anv_disp_flip_done(struct anv_device *dev, uint32_t head, uint64_t seq);
int anv_disp_off(struct anv_device *dev, uint32_t head);

/* Hardware cursor, per head (GM20x: the image and its enable through the core channel, 917D HEAD_SET_CONTROL_CURSOR /
 * OFFSET_CURSOR / CONTEXT_DMA_CURSOR; the position through the head's cursor channel, GK104_DISP_CURSOR, a PIO channel
 * whose writes need no core update). Image and state are kept across mode sets. */
#define ANV_CURSOR_MAX 256
/* argb: w x h A8R8G8B8 pixels (premult: colour premultiplied by alpha), rows of stride bytes, w, h <= 256. Padded
 * transparent to the smallest of 32/64/128/256 that holds it, written into the cursor memory the engine is not
 * reading; a lit head showing the cursor switches to it with one core update (waits for it). */
int anv_disp_cursor_image(struct anv_device *dev, uint32_t head, const uint32_t *argb, uint32_t w, uint32_t h,
			  uint32_t stride, int premult);
/* x, y: the image's top-left in the raster (negative: partly off screen). The position goes through the cursor
 * channel at once (two register writes); a change of visibility is a core update (waits for it). No image: hidden. */
int anv_disp_cursor_set(struct anv_device *dev, uint32_t head, int32_t x, int32_t y, int visible);

/* The head's output LUT (907D HEAD_SET_OUTPUT_LUT, 1025 interpolated entries, NVIDIA's EVO2 format). table: an IOFramebuffer gamma table,
 * channels 1 or 3, count 2..4096 entries each of width bits (1..16; up to 8: one byte per entry, else two),
 * resampled to 1024 entries per channel; NULL: identity (the default). Kept per head and sent with every mode set; a
 * lit head gets it at once (one core update). */
int anv_disp_gamma(struct anv_device *dev, uint32_t head, uint32_t channels, uint32_t count, uint32_t width,
		   const void *table);

/* for the host tests: what a head's LUT and cursor are now */
struct anv_disp_head_debug {
	const void *lut;		/* the live LUT, CPU view (1025 x 8 bytes); NULL none */
	uint64_t lut_vram;
	const void *cursor;		/* the live cursor image, CPU view; NULL none */
	uint64_t cursor_vram;
	uint32_t cursor_size;
	int cursor_chid;		/* the cursor channel's user index (its BAR0 area 0x640000 + chid * 0x1000); -1 none */
	int cursor_shown;
	/* the output the head shows, if lit: its SOR, HDMI mode, audio (ELD given), scrambling, limited-range RGB */
	int sor;			/* -1 not lit */
	int hdmi, audio, scrambled, limited;
};
int anv_disp_debug_head(struct anv_device *dev, uint32_t head, struct anv_disp_head_debug *out);

/* Callbacks. vblank: enable per head; delivered for every vertical blank while enabled. hotplug: an output's
 * connector changed state (re-run anv_disp_detect and anv_disp_edid). */
typedef void anv_vblank_fn(void *arg, uint32_t head, uint64_t time_ns);
typedef void anv_hotplug_fn(void *arg, uint32_t output);
int anv_disp_set_callbacks(struct anv_device *dev, anv_vblank_fn *vblank, anv_hotplug_fn *hotplug, void *arg);
int anv_disp_vblank_enable(struct anv_device *dev, uint32_t head, int on);

#ifdef __cplusplus
}
#endif
#endif

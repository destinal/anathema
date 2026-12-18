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

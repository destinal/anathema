/*	$OpenBSD: pchgpio.c,v 1.19 2025/08/21 03:12:11 jsg Exp $	*/
/*
 * Copyright (c) 2020 Mark Kettenis
 * Copyright (c) 2020 James Hastings
 *
 * Permission to use, copy, modify, and distribute this software for any
 * purpose with or without fee is hereby granted, provided that the above
 * copyright notice and this permission notice appear in all copies.
 *
 * THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
 * WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
 * MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
 * ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
 * WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
 * ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
 * OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.
 */
/*
 * The register-level part of OpenBSD's pchgpio(4), without kernel
 * dependencies so test.cpp can run it against fake registers and against the
 * GPIO tables of real firmware. The IOKit side is in pchgpio.cpp.
 *
 * Differences from OpenBSD, and why:
 * - Every group carries the offset of its first pad's configuration and of
 *   its pad ownership registers. OpenBSD counts pads from the first group it
 *   lists of a community, which is off where the community starts with pads
 *   it doesn't list (GPP_I and GPP_J of Cannon Lake-H, GPP_A and GPP_C of
 *   Alder Lake-S, community 0 of Meteor Lake-P); and its Tiger Lake-H table
 *   has communities 4 and 5 on the wrong register ranges. test.cpp compares
 *   every number with the tables in the ACPI of real laptops.
 * - A pad is taken only if the host owns it in GPIO driver mode and it is a
 *   plain input (pchgpio_pad_check). The bits: Intel's register headers in
 *   Slim Bootloader (BSD-2-Clause-Patent) and the PCH datasheets.
 * - The interrupt routine clears only the status bits it hands on, not all of
 *   a group's: the others are latched for somebody else.
 * - Ice Lake is added, from NetBSD's igpio(4). Meteor Lake-S (INTC1082) is
 *   left out: OpenBSD and the firmware disagree on where GPP_C starts.
 */
#pragma once
#include <stdint.h>
#include <string.h>

#define PCHGPIO_MAXCOM		5
#define PCHGPIO_MAXPINS		480	/* the most a table below reaches */

#define PCHGPIO_CONF_TXSTATE		0x00000001
#define PCHGPIO_CONF_RXSTATE		0x00000002
#define PCHGPIO_CONF_TXDIS		0x00000100
#define PCHGPIO_CONF_RXDIS		0x00000200
#define PCHGPIO_CONF_PMODE_MASK		0x00003c00	/* 0: GPIO */
#define PCHGPIO_CONF_RXINV		0x00800000
#define PCHGPIO_CONF_RXEV_EDGE		0x02000000
#define PCHGPIO_CONF_RXEV_ZERO		0x04000000
#define PCHGPIO_CONF_RXEV_MASK		0x06000000
#define PCHGPIO_CONF_PADRSTCFG_MASK	0xc0000000

#define PCHGPIO_PADBAR		0x00c

/* the interrupt flags of an ACPI GpioInt descriptor (OpenBSD's dsdt.h) */
#define LR_GPIO_POLARITY	(3L << 1)
#define  LR_GPIO_ACTHI		(0L << 1)
#define  LR_GPIO_ACTLO		(1L << 1)
#define  LR_GPIO_ACTBOTH	(2L << 1)
#define LR_GPIO_MODE		(1L << 0)
#define  LR_GPIO_LEVEL		(0L << 0)
#define  LR_GPIO_EDGE		(1L << 0)

struct pchgpio_group {
	uint8_t		bar;		/* which register range of _CRS */
	uint8_t		bank;		/* which IS, IE and HOSTSW_OWN register */
	uint16_t	base;
	uint16_t	limit;
	int16_t		gpiobase;	/* the pin number ACPI gives the first */
	uint16_t	padcfg;		/* PAD_CFG_DW0 of the first pad */
	uint16_t	pad_own;	/* PAD_OWN of the first pad */
};

struct pchgpio_device {
	const struct pchgpio_group *groups;
	int		ngroups;
	uint16_t	pad_size;
	uint16_t	gpi_is;
	uint16_t	gpi_ie;
	uint16_t	hostsw_own;
	uint16_t	padbar;		/* what PCHGPIO_PADBAR must read */
	int		npins;
};

struct pchgpio_match {
	const char	*hid;
	const struct pchgpio_device *device;
};

/* Sunrisepoint-LP */

static const struct pchgpio_group spt_lp_groups[] =
{
	/* Community 0 */
	{ 0, 0, 0, 23, 0, 0x400, 0x20 },		/* GPP_A */
	{ 0, 1, 24, 47, 24, 0x4c0, 0x30 },		/* GPP_B */

	/* Community 1 */
	{ 1, 0, 48, 71, 48, 0x400, 0x20 },		/* GPP_C */
	{ 1, 1, 72, 95, 72, 0x4c0, 0x30 },		/* GPP_D */
	{ 1, 2, 96, 119, 96, 0x580, 0x40 },		/* GPP_E */

	/* Community 3 */
	{ 2, 0, 120, 143, 120, 0x400, 0x20 },	/* GPP_F */
	{ 2, 1, 144, 151, 144, 0x4c0, 0x30 },	/* GPP_G */
};

static const struct pchgpio_device spt_lp_device =
{
	spt_lp_groups, (int)(sizeof(spt_lp_groups) / sizeof(spt_lp_groups[0])),
	/* pad_size, gpi_is, gpi_ie, hostsw_own, padbar */
	8, 0x100, 0x120, 0xd0, 0x400,
	152	/* npins */
};

/* Sunrisepoint-H */

static const struct pchgpio_group spt_h_groups[] =
{
	/* Community 0 */
	{ 0, 0, 0, 23, 0, 0x400, 0x20 },		/* GPP_A */
	{ 0, 1, 24, 47, 24, 0x4c0, 0x2c },		/* GPP_B */

	/* Community 1 */
	{ 1, 0, 48, 71, 48, 0x400, 0x20 },		/* GPP_C */
	{ 1, 1, 72, 95, 72, 0x4c0, 0x2c },		/* GPP_D */
	{ 1, 2, 96, 108, 96, 0x580, 0x38 },		/* GPP_E */
	{ 1, 3, 109, 132, 120, 0x5e8, 0x40 },	/* GPP_F */
	{ 1, 4, 133, 156, 144, 0x6a8, 0x4c },	/* GPP_G */
	{ 1, 5, 157, 180, 168, 0x768, 0x58 },	/* GPP_H */

	/* Community 3 */
	{ 2, 0, 181, 191, 192, 0x400, 0x20 },	/* GPP_I */
};

static const struct pchgpio_device spt_h_device =
{
	spt_h_groups, (int)(sizeof(spt_h_groups) / sizeof(spt_h_groups[0])),
	/* pad_size, gpi_is, gpi_ie, hostsw_own, padbar */
	8, 0x100, 0x120, 0xd0, 0x400,
	203	/* npins */
};

/* Cannon Lake-H */

static const struct pchgpio_group cnl_h_groups[] =
{
	/* Community 0 */
	{ 0, 0, 0, 24, 0, 0x600, 0x20 },		/* GPP_A */
	{ 0, 1, 25, 50, 32, 0x790, 0x30 },		/* GPP_B */

	/* Community 1 */
	{ 1, 0, 51, 74, 64, 0x600, 0x20 },		/* GPP_C */
	{ 1, 1, 75, 98, 96, 0x780, 0x2c },		/* GPP_D */
	{ 1, 2, 99, 106, 128, 0x900, 0x38 },	/* GPP_G */

	/* Community 3 */
	{ 2, 0, 155, 178, 192, 0x600, 0x20 },	/* GPP_K */
	{ 2, 1, 179, 202, 224, 0x780, 0x2c },	/* GPP_H */
	{ 2, 2, 203, 215, 256, 0x900, 0x38 },	/* GPP_E */
	{ 2, 3, 216, 239, 288, 0x9d0, 0x40 },	/* GPP_F */

	/* Community 4 */
	{ 3, 2, 269, 286, 320, 0x740, 0x30 },	/* GPP_I */
	{ 3, 3, 287, 298, 352, 0x860, 0x3c },	/* GPP_J */
};

static const struct pchgpio_device cnl_h_device =
{
	cnl_h_groups, (int)(sizeof(cnl_h_groups) / sizeof(cnl_h_groups[0])),
	/* pad_size, gpi_is, gpi_ie, hostsw_own, padbar */
	16, 0x100, 0x120, 0xc0, 0x600,
	364	/* npins */
};

/* Cannon Lake-LP */

static const struct pchgpio_group cnl_lp_groups[] =
{
	/* Community 0 */
	{ 0, 0, 0, 24, 0, 0x600, 0x20 },		/* GPP_A */
	{ 0, 1, 25, 50, 32, 0x790, 0x30 },		/* GPP_B */
	{ 0, 2, 51, 58, 64, 0x930, 0x40 },		/* GPP_G */

	/* Community 1 */
	{ 1, 0, 68, 92, 96, 0x600, 0x20 },		/* GPP_D */
	{ 1, 1, 93, 116, 128, 0x790, 0x30 },	/* GPP_F */
	{ 1, 2, 117, 140, 160, 0x910, 0x3c },	/* GPP_H */

	/* Community 4 */
	{ 2, 0, 181, 204, 256, 0x600, 0x20 },	/* GPP_C */
	{ 2, 1, 205, 228, 288, 0x780, 0x2c },	/* GPP_E */
};

static const struct pchgpio_device cnl_lp_device =
{
	cnl_lp_groups, (int)(sizeof(cnl_lp_groups) / sizeof(cnl_lp_groups[0])),
	/* pad_size, gpi_is, gpi_ie, hostsw_own, padbar */
	16, 0x100, 0x120, 0xb0, 0x600,
	312	/* npins */
};

/* Ice Lake-LP (from NetBSD's igpio(4) and the firmware's tables) */

static const struct pchgpio_group icl_lp_groups[] =
{
	/* Community 0 */
	{ 0, 0, 0, 7, 0, 0x600, 0x20 },		/* GPP_G */
	{ 0, 1, 8, 33, 32, 0x680, 0x24 },		/* GPP_B */
	{ 0, 2, 34, 58, 64, 0x820, 0x34 },		/* GPP_A */

	/* Community 1 */
	{ 1, 0, 59, 82, 96, 0x600, 0x20 },		/* GPP_H */
	{ 1, 1, 83, 103, 128, 0x780, 0x2c },	/* GPP_D */
	{ 1, 2, 104, 123, 160, 0x8d0, 0x38 },	/* GPP_F */

	/* Community 4 */
	{ 2, 0, 153, 176, 224, 0x600, 0x20 },	/* GPP_C */
	{ 2, 2, 183, 206, 256, 0x7e0, 0x30 },	/* GPP_E */

	/* Community 5 */
	{ 3, 0, 216, 223, 288, 0x600, 0x20 },	/* GPP_R */
	{ 3, 1, 224, 231, 320, 0x680, 0x30 },	/* GPP_S */
};

static const struct pchgpio_device icl_lp_device =
{
	icl_lp_groups, (int)(sizeof(icl_lp_groups) / sizeof(icl_lp_groups[0])),
	/* pad_size, gpi_is, gpi_ie, hostsw_own, padbar */
	16, 0x100, 0x110, 0xb0, 0x600,
	328	/* npins */
};

/* Ice Lake-N (from NetBSD's igpio(4) and the firmware's tables) */

static const struct pchgpio_group icl_n_groups[] =
{
	/* Community 0 */
	{ 0, 1, 9, 34, 32, 0x690, 0x28 },		/* GPP_B */
	{ 0, 2, 35, 55, 64, 0x830, 0x38 },		/* GPP_A */
	{ 0, 3, 56, 63, 96, 0x980, 0x44 },		/* GPP_S */
	{ 0, 4, 64, 71, 128, 0xa00, 0x48 },		/* GPP_R */

	/* Community 1 */
	{ 1, 0, 72, 95, 160, 0x600, 0x20 },		/* GPP_H */
	{ 1, 1, 96, 121, 192, 0x780, 0x2c },	/* GPP_D */
	{ 1, 3, 151, 174, 256, 0xaf0, 0x4c },	/* GPP_C */

	/* Community 4 */
	{ 2, 1, 181, 204, 288, 0x660, 0x24 },	/* GPP_E */

	/* Community 5 */
	{ 3, 0, 205, 212, 0, 0x600, 0x20 },		/* GPP_G */
};

static const struct pchgpio_device icl_n_device =
{
	icl_n_groups, (int)(sizeof(icl_n_groups) / sizeof(icl_n_groups[0])),
	/* pad_size, gpi_is, gpi_ie, hostsw_own, padbar */
	16, 0x100, 0x120, 0xb0, 0x600,
	312	/* npins */
};

/* Tiger Lake-LP, Alder Lake-P */

static const struct pchgpio_group tgl_lp_groups[] =
{
	/* Community 0 */
	{ 0, 0, 0, 25, 0, 0x700, 0x20 },		/* GPP_B */
	{ 0, 1, 26, 41, 32, 0x8a0, 0x30 },		/* GPP_T */
	{ 0, 2, 42, 66, 64, 0x9a0, 0x38 },		/* GPP_A */

	/* Community 1 */
	{ 1, 0, 67, 74, 96, 0x700, 0x20 },		/* GPP_S */
	{ 1, 1, 75, 98, 128, 0x780, 0x24 },		/* GPP_H */
	{ 1, 2, 99, 119, 160, 0x900, 0x30 },	/* GPP_D */
	{ 1, 3, 120, 143, 192, 0xa50, 0x3c },	/* GPP_U */

	/* Community 4 */
	{ 2, 0, 171, 194, 256, 0x700, 0x20 },	/* GPP_C */
	{ 2, 1, 195, 219, 288, 0x880, 0x2c },	/* GPP_F */
	{ 2, 3, 226, 250, 320, 0xa70, 0x40 },	/* GPP_E */

	/* Community 5 */
	{ 3, 0, 260, 267, 352, 0x700, 0x20 },	/* GPP_R */
};

static const struct pchgpio_device tgl_lp_device =
{
	tgl_lp_groups, (int)(sizeof(tgl_lp_groups) / sizeof(tgl_lp_groups[0])),
	/* pad_size, gpi_is, gpi_ie, hostsw_own, padbar */
	16, 0x100, 0x120, 0xb0, 0x700,
	360	/* npins */
};

/* Tiger Lake-H */

static const struct pchgpio_group tgl_h_groups[] =
{
	/* Community 0 */
	{ 0, 0, 0, 24, 0, 0x600, 0x20 },		/* GPP_A */
	{ 0, 1, 25, 44, 32, 0x790, 0x30 },		/* GPP_R */
	{ 0, 2, 45, 70, 64, 0x8d0, 0x3c },		/* GPP_B */

	/* Community 1 */
	{ 1, 0, 79, 104, 128, 0x600, 0x20 },	/* GPP_D */
	{ 1, 1, 105, 128, 160, 0x7a0, 0x30 },	/* GPP_C */
	{ 1, 2, 129, 136, 192, 0x920, 0x3c },	/* GPP_S */
	{ 1, 3, 137, 153, 224, 0x9a0, 0x40 },	/* GPP_G */

	/* Community 3 */
	{ 2, 0, 181, 193, 288, 0x600, 0x20 },	/* GPP_E */
	{ 2, 1, 194, 217, 320, 0x6d0, 0x28 },	/* GPP_F */

	/* Community 4 */
	{ 3, 0, 218, 241, 352, 0x600, 0x20 },	/* GPP_H */
	{ 3, 1, 242, 251, 384, 0x780, 0x2c },	/* GPP_J */
	{ 3, 2, 252, 266, 416, 0x820, 0x34 },	/* GPP_K */

	/* Community 5 */
	{ 4, 0, 267, 281, 448, 0x600, 0x20 },	/* GPP_I */
};

static const struct pchgpio_device tgl_h_device =
{
	tgl_h_groups, (int)(sizeof(tgl_h_groups) / sizeof(tgl_h_groups[0])),
	/* pad_size, gpi_is, gpi_ie, hostsw_own, padbar */
	16, 0x100, 0x120, 0xc0, 0x600,
	463	/* npins */
};

/* Alder Lake-S */

static const struct pchgpio_group adl_s_groups[] =
{
	/* Community 0 */
	{ 0, 0, 0, 24, 0, 0x700, 0xa0 },		/* GPP_I */
	{ 0, 1, 25, 47, 32, 0x890, 0xb0 },		/* GPP_R */
	{ 0, 2, 48, 59, 64, 0xa00, 0xbc },		/* GPP_J */

	/* Community 1 */
	{ 1, 0, 95, 118, 160, 0x700, 0xa0 },	/* GPP_B */
	{ 1, 1, 119, 126, 192, 0x880, 0xac },	/* GPP_G */
	{ 1, 2, 127, 150, 224, 0x900, 0xb0 },	/* GPP_H */

	/* Community 3 */
	{ 2, 1, 160, 175, 256, 0x790, 0xa8 },	/* GPP_A */
	{ 2, 2, 176, 199, 288, 0x890, 0xb0 },	/* GPP_C */

	/* Community 4 */
	{ 3, 0, 200, 207, 320, 0x700, 0xa0 },	/* GPP_S */
	{ 3, 1, 208, 230, 352, 0x780, 0xa4 },	/* GPP_E */
	{ 3, 2, 231, 245, 384, 0x8f0, 0xb0 },	/* GPP_K */
	{ 3, 3, 246, 269, 416, 0x9e0, 0xb8 },	/* GPP_F */

	/* Community 5 */
	{ 4, 0, 270, 294, 448, 0x700, 0xa0 },	/* GPP_D */
};

static const struct pchgpio_device adl_s_device =
{
	adl_s_groups, (int)(sizeof(adl_s_groups) / sizeof(adl_s_groups[0])),
	/* pad_size, gpi_is, gpi_ie, hostsw_own, padbar */
	16, 0x200, 0x220, 0x150, 0x700,
	473	/* npins */
};

/* Alder Lake-N */

static const struct pchgpio_group adl_n_groups[] =
{
	/* Community 0 */
	{ 0, 0, 0, 25, 0, 0x700, 0x20 },		/* GPP_B */
	{ 0, 1, 26, 41, 32, 0x8a0, 0x30 },		/* GPP_T */
	{ 0, 2, 42, 66, 64, 0x9a0, 0x38 },		/* GPP_A */

	/* Community 1 */
	{ 1, 0, 67, 74, 96, 0x700, 0x20 },		/* GPP_S */
	{ 1, 1, 75, 94, 128, 0x780, 0x24 },		/* GPP_I */
	{ 1, 2, 95, 118, 160, 0x8c0, 0x30 },	/* GPP_H */
	{ 1, 3, 119, 139, 192, 0xa40, 0x3c },	/* GPP_D */

	/* Community 4 */
	{ 2, 0, 169, 192, 256, 0x700, 0x20 },	/* GPP_C */
	{ 2, 1, 193, 217, 288, 0x880, 0x2c },	/* GPP_F */
	{ 2, 3, 224, 248, 320, 0xa70, 0x40 },	/* GPP_E */

	/* Community 5 */
	{ 3, 0, 249, 256, 352, 0x700, 0x20 },	/* GPP_R */
};

static const struct pchgpio_device adl_n_device =
{
	adl_n_groups, (int)(sizeof(adl_n_groups) / sizeof(adl_n_groups[0])),
	/* pad_size, gpi_is, gpi_ie, hostsw_own, padbar */
	16, 0x100, 0x120, 0xb0, 0x700,
	360	/* npins */
};

/* Meteor Lake-P */

static const struct pchgpio_group mtl_p_groups[] =
{
	/* Community 0 */
	{ 0, 1, 5, 28, 32, 0x650, 0xb4 },		/* GPP_V */
	{ 0, 2, 29, 52, 64, 0x7d0, 0xc0 },		/* GPP_C */

	/* Community 1 */
	{ 1, 0, 53, 77, 96, 0x600, 0xb0 },		/* GPP_A */
	{ 1, 1, 78, 102, 128, 0x790, 0xc0 },	/* GPP_E */

	/* Community 3 */
	{ 2, 0, 103, 128, 160, 0x600, 0xb0 },	/* GPP_H */
	{ 2, 1, 129, 154, 192, 0x7a0, 0xc0 },	/* GPP_F */

	/* Community 4 */
	{ 3, 0, 184, 191, 288, 0x600, 0xb0 },	/* GPP_S */

	/* Community 5 */
	{ 4, 0, 204, 228, 352, 0x600, 0xb0 },	/* GPP_B */
	{ 4, 1, 229, 253, 384, 0x790, 0xc0 },	/* GPP_D */
};

static const struct pchgpio_device mtl_p_device =
{
	mtl_p_groups, (int)(sizeof(mtl_p_groups) / sizeof(mtl_p_groups[0])),
	/* pad_size, gpi_is, gpi_ie, hostsw_own, padbar */
	16, 0x200, 0x210, 0x140, 0x600,
	409	/* npins */
};

static const struct pchgpio_match pchgpio_devices[] = {
	{ "INT344B", &spt_lp_device },
	{ "INT3450", &cnl_h_device },
	{ "INT3451", &spt_h_device },
	{ "INT3455", &icl_lp_device },
	{ "INT345D", &spt_h_device },
	{ "INT34BB", &cnl_lp_device },
	{ "INT34C3", &icl_n_device },
	{ "INT34C5", &tgl_lp_device },
	{ "INT34C6", &tgl_h_device },
	{ "INTC1055", &tgl_lp_device },
	{ "INTC1056", &adl_s_device },
	{ "INTC1057", &adl_n_device },
	{ "INTC1085", &adl_s_device },
	{ "INTC1083", &mtl_p_device },
	{ "INTC105E", &mtl_p_device },
};
#define PCHGPIO_NDEVICES \
	((int)(sizeof(pchgpio_devices) / sizeof(pchgpio_devices[0])))

static inline const struct pchgpio_device *
pchgpio_lookup(const char *hid)
{
	for (int i = 0; hid && i < PCHGPIO_NDEVICES; i++)
		if (strcmp(pchgpio_devices[i].hid, hid) == 0)
			return pchgpio_devices[i].device;
	return nullptr;
}

/* how many register ranges the device has */
static inline int
pchgpio_nbars(const struct pchgpio_device *d)
{
	return d->groups[d->ngroups - 1].bar + 1;
}

struct pchgpio_regs {
	uint32_t (*read)(void *, int bar, uint32_t);
	void (*write)(void *, int bar, uint32_t, uint32_t);
	void *ctx;
};

/* where everything of one pin is */
struct pchgpio_pin {
	int		bar;
	uint32_t	dw0;		/* PAD_CFG_DW0; DW1 follows */
	uint32_t	own;		/* PAD_OWN */
	uint32_t	host;		/* HOSTSW_OWN */
	uint32_t	is, ie;
	uint32_t	bit;		/* in HOSTSW_OWN, IS and IE */
	int		own_shift;
};

static inline uint32_t
pchgpio_read(const struct pchgpio_regs *r, int bar, uint32_t off)
{
	return r->read(r->ctx, bar, off);
}

static inline void
pchgpio_write(const struct pchgpio_regs *r, int bar, uint32_t off, uint32_t v)
{
	r->write(r->ctx, bar, off, v);
}

/*
 * The tables are for other registers if a community's PADBAR isn't where
 * they say: then nothing here may be touched.
 */
static inline int
pchgpio_layout_ok(const struct pchgpio_regs *r, const struct pchgpio_device *d)
{
	for (int bar = 0; bar < pchgpio_nbars(d); bar++)
		if ((pchgpio_read(r, bar, PCHGPIO_PADBAR) & 0xffff) != d->padbar)
			return 0;
	return 1;
}

static inline const struct pchgpio_group *
pchgpio_find_group(const struct pchgpio_device *d, int pin)
{
	int i, npads;

	for (i = 0; i < d->ngroups; i++) {
		npads = 1 + d->groups[i].limit - d->groups[i].base;

		if (pin >= d->groups[i].gpiobase &&
		    pin < d->groups[i].gpiobase + npads)
			return &d->groups[i];
	}
	return nullptr;
}

static inline int
pchgpio_find_pin(const struct pchgpio_device *d, int pin,
    struct pchgpio_pin *p)
{
	const struct pchgpio_group *group = pchgpio_find_group(d, pin);
	int n;

	if (group == nullptr)
		return 0;
	n = pin - group->gpiobase;
	p->bar = group->bar;
	p->dw0 = group->padcfg + n * d->pad_size;
	/* four bits a pad, two of them used */
	p->own = group->pad_own + n / 8 * 4;
	p->own_shift = n % 8 * 4;
	p->host = d->hostsw_own + group->bank * 4;
	p->is = d->gpi_is + group->bank * 4;
	p->ie = d->gpi_ie + group->bank * 4;
	p->bit = 1U << n;
	return 1;
}

/*
 * Whether the pad may be taken for an interrupt: nullptr, or why not. Only
 * reads.
 */
static inline const char *
pchgpio_pad_check(const struct pchgpio_regs *r, const struct pchgpio_pin *p)
{
	uint32_t dw0;

	/* the management engine's or the sensor hub's: writes are dropped */
	if (pchgpio_read(r, p->bar, p->own) >> p->own_shift & 3)
		return "not the host's pad";
	/* in ACPI mode it raises a GPE and never sets GPI_IS */
	if (!(pchgpio_read(r, p->bar, p->host) & p->bit))
		return "the firmware's pad (ACPI mode)";
	dw0 = pchgpio_read(r, p->bar, p->dw0);
	if (dw0 & PCHGPIO_CONF_PMODE_MASK)
		return "not in GPIO mode";
	if (!(dw0 & PCHGPIO_CONF_TXDIS))
		return "an output";
	return nullptr;
}

/*
 * pchgpio_intr_establish's register change: the trigger from the GpioInt
 * flags, and the input buffer on. IOKit registers a handler disabled and
 * enables it later, so unlike OpenBSD this doesn't touch GPI_IE.
 */
static inline uint32_t
pchgpio_intr_conf(uint32_t reg, uint32_t flags)
{
	reg &= ~(PCHGPIO_CONF_RXEV_MASK | PCHGPIO_CONF_RXINV |
	    PCHGPIO_CONF_RXDIS);
	if ((flags & LR_GPIO_MODE) == LR_GPIO_EDGE)
		reg |= PCHGPIO_CONF_RXEV_EDGE;
	if ((flags & LR_GPIO_POLARITY) == LR_GPIO_ACTLO)
		reg |= PCHGPIO_CONF_RXINV;
	if ((flags & LR_GPIO_POLARITY) == LR_GPIO_ACTBOTH)
		reg |= PCHGPIO_CONF_RXEV_EDGE | PCHGPIO_CONF_RXEV_ZERO;
	return reg;
}

/* the bits pchgpio_intr_conf sets: a locked pad keeps its old ones */
#define PCHGPIO_CONF_INTR \
	(PCHGPIO_CONF_RXEV_MASK | PCHGPIO_CONF_RXINV | PCHGPIO_CONF_RXDIS)

/* "both" is an edge interrupt whatever the mode bit says */
static inline int
pchgpio_is_edge(uint32_t flags)
{
	return (flags & LR_GPIO_MODE) == LR_GPIO_EDGE ||
	    (flags & LR_GPIO_POLARITY) == LR_GPIO_ACTBOTH;
}

/*
 * pchgpio_intr: calls pin_intr for every pin whose status and enable bits are
 * set. It says what to do with the status bit: hand on (cleared first, so
 * that what comes during the handler is kept) or leave. Returns how many
 * pins were on.
 */
static inline int
pchgpio_intr(const struct pchgpio_regs *r, const struct pchgpio_device *d,
    void (*pin_intr)(void *, int pin, const struct pchgpio_pin *), void *arg)
{
	const struct pchgpio_group *g;
	struct pchgpio_pin p;
	uint32_t status;
	int group, bit, found = 0;

	for (group = 0; group < d->ngroups; group++) {
		g = &d->groups[group];

		status = pchgpio_read(r, g->bar, d->gpi_is + g->bank * 4);
		if (status == 0)
			continue;
		status &= pchgpio_read(r, g->bar, d->gpi_ie + g->bank * 4);

		for (bit = 0; bit <= g->limit - g->base; bit++) {
			if (!(status & (1U << bit)))
				continue;
			pchgpio_find_pin(d, g->gpiobase + bit, &p);
			pin_intr(arg, g->gpiobase + bit, &p);
			found++;
		}
	}

	return found;
}

/*
 * The controller's line is shared, so an interrupt with nothing of ours is
 * ordinary. But a source we can't see (a pad of a group that isn't in the
 * tables, a line of the wrong polarity) would hold it for ever: after this
 * many in one second without a pin of ours between them, 1 is returned once
 * and the caller gives the line up. The touchpad is polled then. A storm
 * goes on as fast as the routine can run, which reads a dozen slow registers:
 * 6000 a second in a VM, so 20000 was never reached. ACPI events and the
 * like stay far below this.
 */
#define PCHGPIO_STORM	1000

struct pchgpio_storm {
	uint64_t	second;
	uint32_t	count;
	int		over;
};

static inline int
pchgpio_storm(struct pchgpio_storm *s, int found, uint64_t second)
{
	if (s->over)
		return 0;
	if (found || second != s->second) {
		s->second = second;
		s->count = 0;
	}
	if (found || ++s->count < PCHGPIO_STORM)
		return 0;
	s->over = 1;
	return 1;
}

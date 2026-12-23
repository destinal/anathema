// SPDX-License-Identifier: MIT
// astc.h: ASTC LDR textures decoded by the CPU (no desktop GPU can read them; apps built for Apple silicon bring them). Source of
// everything about the format: the Khronos Data Format Specification 1.3, chapter 23
#pragma once
#include <cstddef>
#include <cstdint>

// one 16-byte block into bw * bh RGBA8 texels (4 bytes each, row by row). Blocks that are illegal or hold HDR colours
// give opaque magenta, the format's error colour
void anaAstcBlock(const uint8_t *block, int bw, int bh, bool srgb, uint8_t *out);

// w * h texels, which start at a block's corner, into RGBA8 rows
void anaAstcImage(const uint8_t *src, size_t srcRow, size_t w, size_t h, int bw, int bh, bool srgb, uint8_t *dst, size_t dstRow);

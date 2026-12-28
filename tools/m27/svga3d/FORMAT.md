# Recordings of the card's command streams

File: 8 bytes "ANASVGA1", then records {u32 type, u32 bytes, payload, padded to 8}. Little endian, all fields u32 unless said. Commands inside EXEC are the raw stream as Mesa wrote it
({u32 id, u32 size, body} ...); object numbers in it (sid, cid, mobid) are the ones given by the records below.
| type | payload | meaning |
|---|---|---|
| 1 CAPS | n, then n values | the table of 3D capabilities the driver was told (index = SVGA3D_DEVCAP_*) |
| 2 CONTEXT | cid | DX context there (the kernel's DX_DEFINE_CONTEXT, its own tables) |
| 3 CONTEXT_END | cid | |
| 4 SURFACE | sid, flags low, flags high, format, levels, samples, pattern, quality, width, height, depth, layers, byte stride, mobid, autogen | = DEFINE_GB_SURFACE_V4 + BIND_GB_SURFACE |
| 5 SURFACE_END | sid | |
| 6 MOB | mobid, pages of 4 KiB | memory object, zeroed |
| 7 MOB_END | mobid | |
| 8 DATA | mobid, offset, then bytes | what the processor changed in it since the last EXEC (only changed 4 KiB pages) |
| 9 EXEC | cid (~0 = none), fence number, then the stream | in order; run it completely |
| 10 EXPECT | mobid, offset, bytes, row length, width, height, format | a picture to look at after the last EXEC (test programs write it) |
The kernel's own commands (tables, definitions, binding) are NOT in the stream; a surface's memory is the host's only after UPDATE_GB_* / back after READBACK_GB_*, as on the card.
LIVE: with ANASVGA_MODEL=/path/to/socket the same records go over a SOCK_STREAM unix socket; MOB carries a memfd (SCM_RIGHTS), so no DATA; each EXEC is answered with {u32 fence, u32 status} when done
and what was read back stands in the memfd. That way ordinary Vulkan tests compare pictures.

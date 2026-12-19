# The shim's own sources (relative to the AnathemaNouveau directory).
COMPAT_SRCS := compat/lib/lk_mem.c compat/lib/lk_sync.c compat/lib/lk_string.c compat/lib/lk_print.c \
	compat/lib/rbtree.c compat/lib/lk_bitmap.c compat/lib/lk_pci.c compat/lib/lk_dma.c compat/lib/lk_irq.c \
	compat/lib/lk_work.c compat/lib/lk_i2c.c compat/lib/lk_firmware.c compat/lib/lk_io.c
# only in the kext: memcpy & co. for the code generator's own calls (libc has them on the host)
COMPAT_KEXT_SRCS := compat/lib/kext_rt.c
GLUE_SRCS := glue/anv.c glue/anv_disp.c glue/anv_cta.c glue/anv_gpu.c glue/anv_regsafe.c glue/gm20x_device.c glue/stubs.c
